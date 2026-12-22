//! What fills a profile's disk. Only reads.

use std::collections::BTreeMap;

use bollard::models::{SystemDataUsageResponse, Volume};
use serde_json::Value;

use crate::{
    Client, EngineError, ErrorCode, Host, Resource, ResourceKind, colima::Colima, resources::Rules,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskPart {
    Images,
    Volumes,
    BuildCache,
    Containers,
    /// Container logs and Docker's own files.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskRow {
    pub part: DiskPart,
    pub size: u64,
    /// How many there are. 0 for [`DiskPart::Other`].
    pub count: usize,
    /// What may go in bulk, at least. Never what may hold data. Only for images and volumes.
    pub removable: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskUse {
    /// How large the profile's disk is.
    pub disk: u64,
    /// Without [`DiskPart::Other`] when the disk itself could not be read.
    pub rows: Vec<DiskRow>,
    pub stopped_containers: usize,
    /// The profile has no disk of its own for data, so the other files include Linux.
    pub with_linux: bool,
}

impl DiskUse {
    /// The sum of the rows. Docker counts some files twice, so this can be a little more than what
    /// the disk itself says.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.rows.iter().map(|row| row.size).sum()
    }
}

/// What Docker says that it uses.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    /// Of all images together, each shared layer once.
    layers: u64,
    /// By ID, what no other image shares.
    images: BTreeMap<String, u64>,
    pub(crate) volumes: BTreeMap<String, u64>,
    volume_count: usize,
    cache: u64,
    cache_count: usize,
    containers: u64,
    container_count: usize,
    stopped: usize,
}

impl Usage {
    /// `None` for a Docker that answers in the older form, without sums.
    pub(crate) fn new(answer: SystemDataUsageResponse) -> Option<Self> {
        // Docker writes -1 for a size that it does not know.
        let size = |item: &Value, key: &str| item.get(key).and_then(Value::as_u64);
        let images = answer.image_usage?;
        let of_image = |item: &Value| {
            let id = item.get("Id")?.as_str()?.to_owned();
            let own = match (size(item, "Size"), size(item, "SharedSize")) {
                (Some(all), Some(shared)) => all.saturating_sub(shared),
                _ => 0,
            };
            Some((id, own))
        };
        let volumes = answer.volume_usage.and_then(|usage| usage.items);
        let volumes = volumes.unwrap_or_default();
        let cache = answer.build_cache_usage.and_then(|usage| usage.items);
        let cache = cache.unwrap_or_default();
        let containers = answer.container_usage.and_then(|usage| usage.items);
        let containers = containers.unwrap_or_default();
        // What the cache shares is counted with the images.
        let own = |item: &&Value| item.get("Shared").and_then(Value::as_bool) != Some(true);
        let is_stopped = |item: &&Value| {
            let state = item.get("State").and_then(Value::as_str);
            matches!(state, Some("created" | "exited" | "dead"))
        };
        Some(Self {
            layers: images
                .total_size
                .and_then(|size| u64::try_from(size).ok())
                .unwrap_or_default(),
            images: images
                .items
                .unwrap_or_default()
                .iter()
                .filter_map(of_image)
                .collect(),
            volume_count: volumes.len(),
            volumes: volume_sizes(volumes),
            cache: cache
                .iter()
                .filter(own)
                .filter_map(|item| size(item, "Size"))
                .sum(),
            cache_count: cache.len(),
            containers: containers
                .iter()
                .filter_map(|item| size(item, "SizeRw"))
                .sum(),
            container_count: containers.len(),
            stopped: containers.iter().filter(is_stopped).count(),
        })
    }

    /// `filled` is what the disk itself says is used.
    fn rows(&self, images: &[Resource], volumes: &[Resource], filled: Option<u64>) -> Vec<DiskRow> {
        let removable = |all: &[Resource], sizes: &BTreeMap<String, u64>| {
            let all = all.iter().filter(|one| one.status.in_bulk());
            Some(all.filter_map(|one| sizes.get(&one.id)).sum())
        };
        let row = |part, size, count, removable| DiskRow {
            part,
            size,
            count,
            removable,
        };
        let mut rows = vec![
            row(
                DiskPart::Images,
                self.layers,
                self.images.len(),
                removable(images, &self.images),
            ),
            row(
                DiskPart::Volumes,
                self.volumes.values().sum(),
                self.volume_count,
                removable(volumes, &self.volumes),
            ),
            row(DiskPart::BuildCache, self.cache, self.cache_count, None),
            row(
                DiskPart::Containers,
                self.containers,
                self.container_count,
                None,
            ),
        ];
        if let Some(filled) = filled {
            let known = rows.iter().map(|row| row.size).sum();
            rows.push(row(DiskPart::Other, filled.saturating_sub(known), 0, None));
        }
        rows
    }
}

/// By name, without those that Docker cannot count.
pub(crate) fn volume_sizes(items: Vec<Value>) -> BTreeMap<String, u64> {
    let size = |item: Value| {
        let volume: Volume = serde_json::from_value(item).ok()?;
        let size = u64::try_from(volume.usage_data?.size).ok()?;
        Some((volume.name, size))
    };
    items.into_iter().filter_map(size).collect()
}

pub(crate) fn too_old() -> EngineError {
    EngineError::new(
        ErrorCode::DockerFailed,
        "This version of Docker does not say what it uses",
    )
    .fix("Update Colima, then restart the profile")
}

/// The part of the disk that is in use, and whether Linux is on it too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Filled {
    pub(crate) bytes: u64,
    pub(crate) with_linux: bool,
}

impl Filled {
    /// Reads what `df -B1` writes: a title, and a line that ends with the used and the free bytes,
    /// a percentage and the folder.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut parts = text.lines().last()?.split_whitespace().rev();
        let folder = parts.next()?;
        let bytes = parts.nth(2)?.parse().ok()?;
        Some(Self {
            bytes,
            with_linux: folder == "/",
        })
    }
}

pub(crate) async fn read(
    host: &Host,
    rules: &Rules,
    client: &Client,
) -> Result<DiskUse, EngineError> {
    let colima = Colima::new(host)?;
    let (profiles, filled, usage, images, volumes) = tokio::join!(
        colima.list(),
        colima.filled(&client.profile),
        rules.usage(client),
        rules.list(client, ResourceKind::Image),
        rules.list(client, ResourceKind::Volume),
    );
    let filled = filled
        .inspect_err(|error| tracing::warn!(%error, "the disk itself was not read"))
        .ok();
    let usage = usage?;
    let profile = profiles?
        .into_iter()
        .find(|profile| profile.name == client.profile);
    Ok(DiskUse {
        disk: profile.map_or(0, |profile| profile.disk),
        rows: usage.rows(&images?, &volumes?, filled.map(|filled| filled.bytes)),
        stopped_containers: usage.stopped,
        with_linux: filled.is_some_and(|filled| filled.with_linux),
    })
}

#[cfg(test)]
mod tests {
    use testkit::json;

    use super::*;
    use crate::{Owner, ResourceStatus};

    fn usage(answer: Value) -> Option<Usage> {
        Usage::new(serde_json::from_value(answer).unwrap())
    }

    /// Two images with a common layer of 600, as Docker 29 writes them.
    fn recorded() -> Usage {
        usage(json!({
            "ImageUsage": { "ActiveCount": 1, "TotalCount": 3, "TotalSize": 1500, "Items": [
                { "Id": "sha256:a", "Size": 1000, "SharedSize": 600, "RepoTags": ["a:1"] },
                { "Id": "sha256:b", "Size": 900, "SharedSize": 600, "RepoTags": ["b:1"] },
                { "Id": "sha256:c", "Size": 200, "SharedSize": -1, "RepoTags": ["c:1"] },
            ] },
            "ContainerUsage": { "TotalSize": 70, "Items": [
                { "Id": "1", "State": "running", "SizeRw": 70 },
                { "Id": "2", "State": "exited" },
            ] },
            "VolumeUsage": { "TotalSize": 5000, "Items": [
                testkit::volume("a-venv", None),
                { "Name": "odd", "Driver": "local", "Mountpoint": "/v", "Scope": "local",
                  "Options": {}, "Labels": {}, "UsageData": { "Size": -1, "RefCount": -1 } },
            ] },
            "BuildCacheUsage": { "TotalSize": 900, "Items": [
                { "ID": "x", "Shared": true, "Size": 870 },
                { "ID": "y", "Shared": false, "Size": 30 },
            ] },
        }))
        .unwrap()
    }

    fn resource(kind: ResourceKind, id: &str, status: ResourceStatus) -> Resource {
        Resource {
            kind,
            id: id.into(),
            name: id.into(),
            tags: vec![],
            owner: Owner::Nobody,
            status,
            likely_data: false,
            used_by: vec![],
            size: None,
            created_at: None,
            driver: None,
            folder: None,
            subnets: vec![],
        }
    }

    fn sizes(rows: &[DiskRow]) -> Vec<u64> {
        rows.iter().map(|row| row.size).collect()
    }

    #[test]
    fn counts_shared_layers_once() {
        let rows = recorded().rows(&[], &[], Some(10_000));
        assert_eq!(sizes(&rows), [1500, 5000, 30, 70, 3400]);
        assert_eq!(rows[1].count, 2, "also the one without a size");
        assert_eq!(recorded().stopped, 1);
        // Docker's own sums can be more than the disk has.
        assert_eq!(sizes(&recorded().rows(&[], &[], Some(100)))[4], 0);
        assert_eq!(recorded().rows(&[], &[], None).len(), 4);
    }

    #[test]
    fn removable_is_only_what_may_go_in_bulk() {
        use ResourceStatus::{InUse, LikelyData, Rebuildable, Unknown, Unused};
        let image = |id, status| resource(ResourceKind::Image, id, status);
        let images = [
            image("sha256:a", Unused),
            image("sha256:b", InUse),
            image("sha256:c", Unused),
        ];
        let removable = |status| {
            let volume = resource(ResourceKind::Volume, "a-venv", status);
            let rows = recorded().rows(&images, &[volume], None);
            (rows[0].removable, rows[1].removable)
        };
        // Only its own layers, and nothing for the one that Docker did not say.
        assert_eq!(removable(Rebuildable), (Some(400), Some(5000)));
        for status in [LikelyData, Unknown, InUse] {
            assert_eq!(removable(status).1, Some(0), "{status:?}");
        }
    }

    #[test]
    fn empty_and_old_answers() {
        let empty = usage(json!({
            "ImageUsage": {}, "ContainerUsage": {}, "VolumeUsage": {}, "BuildCacheUsage": {},
        }));
        assert_eq!(empty, Some(Usage::default()));
        assert_eq!(usage(json!({ "LayersSize": 5, "Images": [] })), None);
    }

    #[test]
    fn reads_what_df_writes() {
        let text = |line: &str| {
            format!("Filesystem  1B-blocks  Used  Available Use% Mounted on\n{line}\n")
        };
        let own = Filled::parse(&text(
            "/dev/vdb1 105087164416 51670077440 48031707136  52% /var/lib/docker",
        ));
        assert_eq!(
            own,
            Some(Filled {
                bytes: 51_670_077_440,
                with_linux: false
            })
        );
        let root = Filled::parse(&text("/dev/root 19682557952 1909649408 17756131328 10% /"));
        assert!(root.unwrap().with_linux);
        for wrong in ["", "df: no such file", "a b c d e"] {
            assert_eq!(Filled::parse(wrong), None, "{wrong}");
        }
    }
}
