//! Volumes, images and networks: what uses them, and which of them can go.
//!
//! The rules about data are here, so no front end can skip one. A volume that may hold data goes
//! only when a person saw that and agreed.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
    time::{Duration, Instant},
};

use regex::RegexSet;
use time::OffsetDateTime;
use tokio::sync::Mutex;

use crate::{
    Client, Confirmed, Container, EngineError, ErrorCode, Outcome, Plan, Target, disk::Usage,
    docker::Connection, token::Token,
};

/// Docker walks through every file to know a volume's size.
const SIZES_LAST: Duration = Duration::from_mins(5);
/// Where databases keep their data, each with everything below it.
const DATA_PATHS: [&str; 5] = [
    "/var/lib/postgresql",
    "/var/lib/mysql",
    "/var/lib/redis",
    "/bitnami",
    "/data",
];
const DATA_NAMES: [&str; 6] = ["pgdata", "postgres", "mysql", "mariadb", "mongo", "redis"];
/// Docker makes them, and does not let them go.
const OWN_NETWORKS: [&str; 3] = ["bridge", "host", "none"];
/// Of an ID, where people read it.
const SHORT: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResourceKind {
    Volume,
    Image,
    Network,
}

impl ResourceKind {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::Image => "image",
            Self::Network => "network",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ResourceStatus {
    InUse,
    Unused,
    /// A volume that a pattern in the config says can be made again.
    Rebuildable,
    /// A volume named like a database.
    LikelyData,
    /// Any other volume. Treated as data.
    Unknown,
}

impl ResourceStatus {
    /// Whether nothing is lost with it.
    #[must_use]
    pub fn in_bulk(self) -> bool {
        matches!(self, Self::Unused | Self::Rebuildable)
    }

    /// Whether it can be removed at all.
    #[must_use]
    pub fn is_unused(self) -> bool {
        self != Self::InUse
    }

    /// Whether "select all" can take it along. What looks like a database is chosen by itself.
    #[must_use]
    pub fn goes_with_all(self) -> bool {
        self.is_unused() && self != Self::LikelyData
    }

    /// Whether it goes only when a person agreed to lose what is in it.
    #[must_use]
    pub fn may_hold_data(self) -> bool {
        matches!(self, Self::LikelyData | Self::Unknown)
    }
}

/// The project that something belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    Project(String),
    /// Used by containers of several.
    Shared,
    Nobody,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    pub kind: ResourceKind,
    /// Of a volume, its full name.
    pub id: String,
    /// To show, and to type.
    pub name: String,
    /// All names of an image.
    pub tags: Vec<String>,
    pub owner: Owner,
    pub status: ResourceStatus,
    /// A volume that a database seems to use, also while it is in use.
    pub likely_data: bool,
    /// The containers that use it, also stopped ones.
    pub used_by: Vec<Target>,
    /// Of a volume, only when it was read a short while ago.
    pub size: Option<u64>,
    pub created_at: Option<OffsetDateTime>,
    /// Of a volume or a network.
    pub driver: Option<String>,
    /// The folder of a volume, inside Colima's machine.
    pub folder: Option<String>,
    /// The addresses of a network.
    pub subnets: Vec<String>,
}

/// As Docker lists it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Raw {
    pub(crate) id: String,
    pub(crate) tags: Vec<String>,
    pub(crate) project: Option<String>,
    pub(crate) unnamed: bool,
    pub(crate) size: Option<u64>,
    pub(crate) created_at: Option<OffsetDateTime>,
    pub(crate) driver: Option<String>,
    pub(crate) folder: Option<String>,
    pub(crate) subnets: Vec<String>,
}

/// What the config says, and what takes long to read. One for the whole program.
#[derive(Debug, Clone)]
pub(crate) struct Rules {
    rebuildable: RegexSet,
    /// By profile. Locked while Docker counts, so that it never does so twice at once.
    sizes: Arc<Mutex<HashMap<String, Sizes>>>,
}

#[derive(Debug)]
struct Sizes {
    read_at: Instant,
    volumes: BTreeMap<String, u64>,
}

impl Rules {
    pub(crate) fn new(rebuildable: &[String]) -> Result<Self, regex::Error> {
        Ok(Self {
            rebuildable: RegexSet::new(rebuildable)?,
            sizes: Arc::default(),
        })
    }

    /// Sorted by name.
    pub(crate) async fn list(
        &self,
        client: &Client,
        kind: ResourceKind,
    ) -> Result<Vec<Resource>, EngineError> {
        let (raw, containers) = tokio::join!(
            read(&client.connection, kind),
            client.connection.containers_in_brief(),
        );
        let containers = containers?;
        let mut all: Vec<_> = raw?
            .into_iter()
            .map(|raw| self.resource(kind, raw, &containers))
            .collect();
        // Not worth a wait: whoever counts now has the lock.
        if kind == ResourceKind::Volume
            && let Ok(sizes) = self.sizes.try_lock()
            && let Some(sizes) = sizes.get(&client.profile)
            && sizes.read_at.elapsed() < SIZES_LAST
        {
            for volume in &mut all {
                volume.size = sizes.volumes.get(&volume.id).copied();
            }
        }
        all.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        Ok(all)
    }

    /// By the full name of the volume. Can take many seconds, or none when they are known.
    pub(crate) async fn volume_sizes(
        &self,
        client: &Client,
    ) -> Result<BTreeMap<String, u64>, EngineError> {
        let mut known = self.sizes.lock().await;
        if let Some(sizes) = known.get(&client.profile)
            && sizes.read_at.elapsed() < SIZES_LAST
        {
            return Ok(sizes.volumes.clone());
        }
        let volumes = client.connection.volume_sizes().await?;
        let sizes = Sizes {
            read_at: Instant::now(),
            volumes: volumes.clone(),
        };
        known.insert(client.profile.clone(), sizes);
        Ok(volumes)
    }

    /// Always read again, and kept for [`Rules::volume_sizes`].
    pub(crate) async fn usage(&self, client: &Client) -> Result<Usage, EngineError> {
        let mut known = self.sizes.lock().await;
        let usage = client.connection.usage().await?;
        let sizes = Sizes {
            read_at: Instant::now(),
            volumes: usage.volumes.clone(),
        };
        known.insert(client.profile.clone(), sizes);
        Ok(usage)
    }

    fn resource(&self, kind: ResourceKind, raw: Raw, containers: &[Container]) -> Resource {
        let users: Vec<&Container> = containers
            .iter()
            .filter(|container| uses(container, kind, &raw))
            .collect();
        let likely_data = kind == ResourceKind::Volume
            && (is_named_like_data(&raw)
                || users
                    .iter()
                    .any(|container| is_mounted_as_data(container, &raw.id)));
        let in_use = match kind {
            // Docker lets it go while only stopped containers need it.
            ResourceKind::Network => users.iter().any(|container| container.is_up()),
            ResourceKind::Volume | ResourceKind::Image => !users.is_empty(),
        };
        let status = if in_use {
            ResourceStatus::InUse
        } else if kind != ResourceKind::Volume {
            ResourceStatus::Unused
        } else if likely_data {
            ResourceStatus::LikelyData
        } else if !raw.unnamed && self.rebuildable.is_match(&raw.id) {
            ResourceStatus::Rebuildable
        } else {
            // Also every unnamed one. What it was mounted at went with its container.
            ResourceStatus::Unknown
        };
        let name = match kind {
            ResourceKind::Volume if raw.unnamed => short(&raw.id),
            ResourceKind::Volume => raw.id.clone(),
            ResourceKind::Image | ResourceKind::Network => match raw.tags.first() {
                Some(name) => name.clone(),
                None => format!("<none> {}", short(&raw.id)),
            },
        };
        Resource {
            kind,
            name,
            owner: owner(raw.project, &users),
            status,
            likely_data,
            used_by: users.into_iter().map(Target::from).collect(),
            size: raw.size,
            created_at: raw.created_at,
            driver: raw.driver,
            folder: raw.folder,
            subnets: raw.subnets,
            tags: if kind == ResourceKind::Image {
                raw.tags
            } else {
                vec![]
            },
            id: raw.id,
        }
    }

    pub(crate) async fn plan(
        &self,
        client: &Client,
        kind: ResourceKind,
        ids: &[String],
    ) -> Result<Plan, EngineError> {
        plan(&client.profile, kind, ids, &self.list(client, kind).await?)
    }

    /// Goes on when one fails.
    pub(crate) async fn remove(
        &self,
        client: &Client,
        kind: ResourceKind,
        ids: &[String],
        token: &str,
        data_agreed: bool,
    ) -> Result<Confirmed, EngineError> {
        let all = self.list(client, kind).await?;
        let plan = plan(&client.profile, kind, ids, &all)?;
        if plan.token != token {
            return Ok(Confirmed::Changed(plan));
        }
        if !plan.data.is_empty() && !data_agreed {
            return Err(EngineError::new(
                ErrorCode::NameNeeded,
                format!("{} may hold data, so it stays", plan.data.join(", ")),
            )
            .fix("Ask the user first"));
        }
        let mut outcomes = Vec::new();
        for target in plan.items {
            let agreed = all.iter().find(|resource| resource.id == target.id);
            let result = match agreed {
                Some(agreed) => self.remove_one(client, agreed).await,
                None => Err(gone(kind)),
            };
            outcomes.push(Outcome { target, result });
        }
        Ok(Confirmed::Done(outcomes))
    }

    /// Reads it again first: a long list takes time, and something may use it by now.
    async fn remove_one(&self, client: &Client, agreed: &Resource) -> Result<(), EngineError> {
        let kind = agreed.kind;
        let all = self.list(client, kind).await?;
        let now = all
            .iter()
            .find(|resource| resource.id == agreed.id)
            .ok_or_else(|| gone(kind))?;
        if now.status == ResourceStatus::InUse {
            return Err(in_use(now));
        }
        if fingerprint(now) != fingerprint(agreed) {
            return Err(EngineError::new(
                ErrorCode::InUse,
                format!("{} changed in the meantime, so it stays", now.name),
            )
            .fix("Look at it again"));
        }
        let connection = &client.connection;
        match kind {
            ResourceKind::Volume => connection.remove_volume(&now.id, &now.name).await,
            ResourceKind::Network => connection.remove_network(&now.id, &now.name).await,
            ResourceKind::Image if now.tags.is_empty() => {
                connection.remove_image(&now.id, &now.name).await
            }
            // By its ID, Docker wants force for an image with several tags.
            ResourceKind::Image => {
                for tag in &now.tags {
                    connection.remove_image(tag, tag).await?;
                }
                Ok(())
            }
        }
    }
}

async fn read(connection: &Connection, kind: ResourceKind) -> Result<Vec<Raw>, EngineError> {
    match kind {
        ResourceKind::Volume => connection.list_volumes().await,
        ResourceKind::Image => connection.list_images().await,
        ResourceKind::Network => {
            let mut networks = connection.list_networks().await?;
            networks.retain(|raw| {
                let own = |name: &String| OWN_NETWORKS.contains(&name.as_str());
                !raw.tags.iter().any(own)
            });
            Ok(networks)
        }
    }
}

fn uses(container: &Container, kind: ResourceKind, raw: &Raw) -> bool {
    match kind {
        ResourceKind::Volume => {
            let mut mounts = container.mounts.iter();
            mounts.any(|mount| mount.name.as_ref() == Some(&raw.id))
        }
        // By name too. When in doubt, it is in use.
        ResourceKind::Image => container.image_id == raw.id || raw.tags.contains(&container.image),
        ResourceKind::Network => {
            let mut networks = container.networks.iter();
            networks.any(|network| raw.tags.contains(network))
        }
    }
}

fn owner(project: Option<String>, users: &[&Container]) -> Owner {
    if let Some(project) = project {
        return Owner::Project(project);
    }
    let projects: BTreeSet<_> = users.iter().map(|user| user.project.as_ref()).collect();
    let mut projects = projects.into_iter();
    match (projects.next(), projects.next()) {
        (Some(_), Some(_)) => Owner::Shared,
        (Some(Some(project)), None) => Owner::Project(project.clone()),
        _ => Owner::Nobody,
    }
}

fn is_mounted_as_data(container: &Container, volume: &str) -> bool {
    let mut mounts = container.mounts.iter();
    mounts.any(|mount| {
        let below = |path: &&str| {
            let rest = mount.destination.strip_prefix(*path);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        mount.name.as_deref() == Some(volume) && DATA_PATHS.iter().any(below)
    })
}

fn is_named_like_data(raw: &Raw) -> bool {
    if raw.unnamed {
        // Its name is a random number.
        return false;
    }
    let name = raw.id.to_lowercase();
    let mut words = name.split(|c: char| !c.is_alphanumeric());
    DATA_NAMES.iter().any(|part| name.contains(part))
        // Not anywhere in a word, or a sandbox would be a database.
        || words.any(|word| word.starts_with("db") || word.ends_with("db"))
}

fn short(id: &str) -> String {
    let id = id.strip_prefix("sha256:").unwrap_or(id);
    id.chars().take(SHORT).collect()
}

fn gone(kind: ResourceKind) -> EngineError {
    EngineError::new(
        ErrorCode::NoSuchResource,
        format!("The {} no longer exists", kind.word()),
    )
}

fn in_use(resource: &Resource) -> EngineError {
    let names: Vec<_> = resource.used_by.iter().map(|user| &*user.name).collect();
    EngineError::new(
        ErrorCode::InUse,
        format!("{} is in use, so it cannot be removed", resource.name),
    )
    .cause(format!("Used by {}", names.join(", ")))
    .fix("Remove the containers that use it first")
}

/// What an agreement to remove it was about.
fn fingerprint(resource: &Resource) -> Vec<String> {
    let created = resource.created_at.map(OffsetDateTime::unix_timestamp);
    let mut parts = vec![
        resource.id.clone(),
        format!("{:?}", resource.status),
        format!("{created:?}"),
        resource.tags.len().to_string(),
    ];
    parts.extend(resource.tags.iter().cloned());
    parts.extend(resource.used_by.iter().map(|user| user.id.clone()));
    parts
}

fn plan(
    profile: &str,
    kind: ResourceKind,
    ids: &[String],
    all: &[Resource],
) -> Result<Plan, EngineError> {
    let mut items: Vec<&Resource> = Vec::new();
    // Each once, and in one order, so that the same request gives the same token.
    for id in ids.iter().collect::<BTreeSet<_>>() {
        let found = all.iter().find(|resource| resource.id == *id);
        let resource = found.ok_or_else(|| gone(kind))?;
        if resource.status == ResourceStatus::InUse {
            return Err(in_use(resource));
        }
        items.push(resource);
    }
    let mut token = Token::new("remove resources");
    token.add(profile);
    token.add(kind.word());
    for item in &items {
        let parts = fingerprint(item);
        token.add(&parts.len().to_string());
        parts.iter().for_each(|part| token.add(part));
    }
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let data = items.iter().filter(|item| item.status.may_hold_data());
    Ok(Plan {
        warnings: warnings(&items),
        items: items
            .iter()
            .map(|item| Target {
                id: item.id.clone(),
                name: item.name.clone(),
            })
            .collect(),
        token: token.finish(),
        data: data.map(|item| item.name.clone()).collect(),
    })
}

/// One for each, but the same words about many volumes would hide the others.
fn warnings(items: &[&Resource]) -> Vec<String> {
    let is_unknown = |item: &&&Resource| item.status == ResourceStatus::Unknown;
    let unknown = items.iter().filter(is_unknown).count();
    let items = items.iter();
    let each = items.filter(|item| unknown < 2 || !is_unknown(item));
    let mut all: Vec<_> = each.filter_map(|item| warning(item)).collect();
    if unknown > 1 {
        all.push(format!(
            "Nothing says what is in {unknown} of these volumes. Their data cannot be brought back."
        ));
    }
    all
}

fn warning(item: &Resource) -> Option<String> {
    let name = &item.name;
    match item.status {
        ResourceStatus::LikelyData => Some(format!(
            "{name} is named like a database. Its data cannot be brought back."
        )),
        ResourceStatus::Unknown => Some(format!(
            "Nothing says what is in {name}. Its data cannot be brought back."
        )),
        ResourceStatus::Unused if item.tags.len() > 1 => Some(format!(
            "{name} goes with all its names: {}",
            item.tags.join(", ")
        )),
        ResourceStatus::Unused if !item.used_by.is_empty() => {
            let names: Vec<_> = item.used_by.iter().map(|user| &*user.name).collect();
            Some(format!(
                "Stopped containers need {name} to start again: {}",
                names.join(", ")
            ))
        }
        _ => None,
    }
}

/// Finds one by its name, one of its tags, or the start of its ID.
pub fn find_resource<'a>(all: &'a [Resource], query: &str) -> Result<&'a Resource, EngineError> {
    let exact = all.iter().find(|resource| {
        resource.id == query
            || resource.name == query
            || resource.tags.iter().any(|tag| tag == query)
            || resource
                .tags
                .iter()
                .any(|tag| tag.strip_suffix(":latest") == Some(query))
    });
    if let Some(found) = exact {
        return Ok(found);
    }
    let start = |resource: &&Resource| {
        let id = resource.id.strip_prefix("sha256:").unwrap_or(&resource.id);
        // Only an ID. The start of a volume's name is too easy to get wrong.
        let is_id = id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit());
        is_id && query.len() >= 4 && id.starts_with(query)
    };
    let mut found = all.iter().filter(start);
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (Some(_), Some(_)) => Err(EngineError::new(
            ErrorCode::AmbiguousResource,
            format!("Several IDs start with {query}"),
        )
        .fix("Give more of the ID")),
        (None, _) => Err(EngineError::new(
            ErrorCode::NoSuchResource,
            format!("There is no {query}"),
        )
        .fix("List them to see their names")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ContainerState, Mount, MountKind, query::tests::container};

    const HEX: &str = "0db1c2d3e4f50617283940516273849505162738495a6b7c8d9e0f1a2b3c4d5e";

    fn rules() -> Rules {
        Rules::new(&["-venv$".into(), "node[-_]modules$".into(), "^all".into()]).unwrap()
    }

    fn volume(name: &str) -> Raw {
        Raw {
            id: name.into(),
            unnamed: name == HEX,
            ..Raw::default()
        }
    }

    fn user(name: &str, project: Option<&str>, volume: &str, path: &str) -> Container {
        Container {
            mounts: vec![Mount {
                kind: MountKind::Volume,
                name: Some(volume.into()),
                source: "/v".into(),
                destination: path.into(),
                writable: true,
            }],
            image: "app:1".into(),
            image_id: "sha256:app".into(),
            networks: vec!["net".into()],
            ..container(name, project, ContainerState::Exited)
        }
    }

    fn status(raw: Raw, users: &[Container]) -> ResourceStatus {
        rules().resource(ResourceKind::Volume, raw, users).status
    }

    #[test]
    fn every_volume_has_the_right_status() {
        use ResourceStatus::{InUse, LikelyData, Rebuildable, Unknown};
        for (name, expected) in [
            ("shop-venv", Rebuildable),
            ("shop_node_modules", Rebuildable),
            ("sandbox-venv", Rebuildable),
            // Data wins over a pattern.
            ("db-venv", LikelyData),
            ("mydb_node-modules", LikelyData),
            ("all-PgData", LikelyData),
            ("shop_postgres", LikelyData),
            ("cache", Unknown),
            (HEX, Unknown),
        ] {
            assert_eq!(status(volume(name), &[]), expected, "{name}");
            let users = [user("a", None, name, "/x")];
            assert_eq!(status(volume(name), &users), InUse, "{name}");
        }
    }

    #[test]
    fn an_unnamed_volume_always_may_hold_data() {
        // Not even with a pattern that matches everything.
        let all = Rules::new(&[".*".into()]).unwrap();
        let path = "/var/lib/postgresql/data";
        let users = [user("db", Some("shop"), HEX, path)];
        let before = all.resource(ResourceKind::Volume, volume(HEX), &users);
        assert!(before.likely_data && before.status == ResourceStatus::InUse);
        let after = all.resource(ResourceKind::Volume, volume(HEX), &[]);
        assert!(!after.status.in_bulk() && after.status.may_hold_data());
        let ids = [HEX.to_owned(), "x-venv".to_owned()];
        let other = all.resource(ResourceKind::Volume, volume("x-venv"), &[]);
        let plan = plan("p", ResourceKind::Volume, &ids, &[after, other]).unwrap();
        assert_eq!(plan.data, [&HEX[..12]]);
        assert_eq!(plan.warnings.len(), 1);
    }

    #[test]
    fn a_database_path_counts_with_everything_below_it() {
        for (path, expected) in [
            ("/data", true),
            ("/data/db", true),
            ("/database", false),
            ("/var/lib/mysql", true),
            ("/app/data", false),
        ] {
            let users = [user("a", None, "v", path)];
            let volume = rules().resource(ResourceKind::Volume, volume("v"), &users);
            assert_eq!(volume.likely_data, expected, "{path}");
        }
    }

    #[test]
    fn images_and_networks() {
        let raw = |id: &str, tag: &str| Raw {
            id: id.into(),
            tags: vec![tag.into()],
            ..Raw::default()
        };
        let mut users = [user("a", Some("shop"), "v", "/x")];
        let check = |kind, raw, users: &[Container]| rules().resource(kind, raw, users).status;
        // A stopped container keeps its image in use, and not its network.
        let image = || raw("sha256:app", "app:1");
        assert_eq!(
            check(ResourceKind::Image, image(), &users),
            ResourceStatus::InUse
        );
        assert_eq!(
            check(ResourceKind::Image, image(), &[]),
            ResourceStatus::Unused
        );
        let network = || raw("n1", "net");
        let unused = rules().resource(ResourceKind::Network, network(), &users);
        assert_eq!(unused.status, ResourceStatus::Unused);
        assert_eq!(unused.owner, Owner::Project("shop".into()));
        assert!(warning(&unused).unwrap().ends_with("start again: a-name"));
        users[0].state = ContainerState::Running;
        let used = check(ResourceKind::Network, network(), &users);
        assert_eq!(used, ResourceStatus::InUse);
    }

    #[test]
    fn belongs_to_its_label_or_to_what_uses_it() {
        let both = [
            user("a", Some("shop"), "v", "/x"),
            user("b", Some("blog"), "v", "/x"),
        ];
        let owner = |project: Option<&str>, users: &[Container]| {
            let raw = Raw {
                project: project.map(str::to_owned),
                ..volume("v")
            };
            rules().resource(ResourceKind::Volume, raw, users).owner
        };
        assert_eq!(owner(None, &both), Owner::Shared);
        assert_eq!(owner(None, &both[..1]), Owner::Project("shop".into()));
        assert_eq!(owner(Some("other"), &both), Owner::Project("other".into()));
        assert_eq!(owner(None, &[]), Owner::Nobody);
        assert_eq!(owner(None, &[user("c", None, "v", "/x")]), Owner::Nobody);
    }

    #[test]
    fn many_unknown_volumes_share_a_warning() {
        let make = |name: &str| rules().resource(ResourceKind::Volume, volume(name), &[]);
        let all = [make("one"), make("two"), make("shop_db"), make("a-venv")];
        let ids = all.each_ref().map(|one| one.id.clone());
        let plan = plan("p", ResourceKind::Volume, &ids, &all).unwrap();
        assert_eq!(plan.data.len(), 3);
        assert_eq!(plan.warnings.len(), 2, "{:?}", plan.warnings);
        assert!(plan.warnings[0].starts_with("shop_db is named like a database"));
        assert!(plan.warnings[1].contains("in 2 of these volumes"));
    }

    #[test]
    fn a_token_stands_for_what_was_shown() {
        let make = |raw: Raw| rules().resource(ResourceKind::Volume, raw, &[]);
        let token = |profile: &str, all: &[Resource]| {
            let ids: Vec<_> = all.iter().map(|one| one.id.clone()).collect();
            plan(profile, ResourceKind::Volume, &ids, all)
                .unwrap()
                .token
        };
        let first = [make(volume("a-venv")), make(volume("b-venv"))];
        let turned = [first[1].clone(), first[0].clone()];
        assert_eq!(token("p", &first), token("p", &turned));
        assert_ne!(token("p", &first), token("other", &first));
        assert_ne!(token("p", &first), token("p", &first[..1]));
        // Made again with the same name.
        let again = make(Raw {
            created_at: Some(OffsetDateTime::UNIX_EPOCH),
            ..volume("a-venv")
        });
        assert_ne!(token("p", &first[..1]), token("p", &[again]));
    }

    #[test]
    fn finds_by_name_tag_or_start_of_the_id() {
        let mut image =
            rules().resource(ResourceKind::Image, volume(&format!("sha256:{HEX}")), &[]);
        image.tags = vec!["app:latest".into(), "app:2".into()];
        let all = [
            image,
            rules().resource(ResourceKind::Volume, volume("cache"), &[]),
        ];
        for query in ["app:2", "app", "0db1", HEX] {
            assert_eq!(find_resource(&all, query).unwrap().id, all[0].id, "{query}");
        }
        for query in ["cach", "0db", ""] {
            let error = find_resource(&all, query).unwrap_err();
            assert_eq!(error.code, ErrorCode::NoSuchResource, "{query}");
        }
    }

    async fn connected(
        volumes: &[testkit::Value],
    ) -> (testkit::FakeDocker, Client, tempfile::TempDir) {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("d.sock");
        let docker = testkit::FakeDocker::start(&socket);
        docker.set_resources("volumes", volumes);
        let connection = Connection::open(&socket).await.unwrap();
        (docker, Client::new(connection, "p"), folder)
    }

    fn uses_volume(name: &str) -> testkit::Value {
        let mut container = testkit::container("late", "exited");
        container["Mounts"] = testkit::json!([
            { "Type": "volume", "Name": name, "Source": "/v", "Destination": "/x", "RW": true }
        ]);
        container
    }

    #[tokio::test]
    async fn what_comes_into_use_is_not_removed() {
        let volumes = ["a-venv", "b-venv", "c-venv"].map(|name| testkit::volume(name, None));
        let (docker, client, _folder) = connected(&volumes).await;
        let ids = ["a-venv", "b-venv", "c-venv"].map(str::to_owned);
        let (rules, kind) = (rules(), ResourceKind::Volume);
        let plan = rules.plan(&client, kind, &ids).await.unwrap();

        // While the removal is under way.
        docker.set_after_removal("a-venv", &[uses_volume("b-venv")]);
        let done = rules.remove(&client, kind, &ids, &plan.token, false).await;
        let Confirmed::Done(done) = done.unwrap() else {
            panic!("nothing changed before it began");
        };
        let codes: Vec<_> = done
            .iter()
            .map(|one| one.result.as_ref().err().map(|error| error.code))
            .collect();
        assert_eq!(codes, [None, Some(ErrorCode::InUse), None]);
        let changes = docker.changes();
        assert_eq!(changes.len(), 2, "{changes:?}");
        assert!(changes.iter().all(|change| !change.contains("force=true")));
        assert!(changes.iter().all(|change| !change.contains("b-venv")));

        // While the dialog is open.
        docker.set_resources("volumes", &volumes);
        docker.set(&[]);
        let plan = rules.plan(&client, kind, &ids).await.unwrap();
        docker.set(&[uses_volume("a-venv")]);
        let done = rules.remove(&client, kind, &ids, &plan.token, false).await;
        assert_eq!(done.unwrap_err().code, ErrorCode::InUse);
        assert_eq!(docker.changes().len(), 2, "nothing more was removed");
    }

    #[tokio::test]
    async fn data_goes_only_when_agreed() {
        let volumes = [testkit::volume("shop_db", None)];
        let (docker, client, _folder) = connected(&volumes).await;
        let ids = ["shop_db".to_owned()];
        let (rules, kind) = (rules(), ResourceKind::Volume);
        let plan = rules.plan(&client, kind, &ids).await.unwrap();
        assert_eq!(plan.data, ids);
        let done = rules.remove(&client, kind, &ids, &plan.token, false).await;
        assert_eq!(done.unwrap_err().code, ErrorCode::NameNeeded);
        assert_eq!(docker.changes(), Vec::<String>::new());
        let done = rules.remove(&client, kind, &ids, &plan.token, true).await;
        assert!(matches!(done, Ok(Confirmed::Done(done)) if done[0].result.is_ok()));
    }

    #[tokio::test]
    async fn sizes_are_counted_once_and_kept() {
        let (docker, client, _folder) = connected(&[testkit::volume("v", None)]).await;
        let (rules, kind) = (rules(), ResourceKind::Volume);
        assert_eq!(rules.list(&client, kind).await.unwrap()[0].size, None);
        let (one, two) = tokio::join!(rules.volume_sizes(&client), rules.volume_sizes(&client));
        assert_eq!(one.unwrap(), two.unwrap());
        assert_eq!(docker.counts(), 1);
        assert_eq!(rules.list(&client, kind).await.unwrap()[0].size, Some(5000));
    }

    /// A clean-up has to list its items. These endpoints pick them on their own.
    #[test]
    fn only_what_was_listed_can_go() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        let mut folders = vec![root.to_path_buf()];
        let mut files = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|end| end == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    let call = concat!("pru", "ne_");
                    let flag = concat!("\"pru", "ne\"");
                    let endpoint = concat!("/pru", "ne");
                    let found = [call, flag, endpoint]
                        .iter()
                        .any(|word| text.contains(word));
                    assert!(!found, "{}", path.display());
                    files += 1;
                }
            }
        }
        assert!(files > 50, "it looked in the right place");
    }
}
