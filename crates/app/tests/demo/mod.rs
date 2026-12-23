//! What the pictures of the website show. All of it is made up.

use std::{collections::BTreeMap, time::Duration};

use engine::{
    Container, ContainerState, Ended, Health, KnownProject, LogUpdate, Mount, MountKind, Port,
    Reading, Resource, ResourceKind, ResourceStatus,
};
use time::OffsetDateTime;

use crate::common::{self, UNNAMED, container, resource};

const SHOP: Option<&str> = Some("bookshop");
const WISHLIST: &str = "bookshop-wt-wishlist";

fn port(private: u16, public: u16) -> Vec<Port> {
    vec![Port {
        private,
        public: Some(public),
        protocol: "tcp",
    }]
}

pub(crate) fn containers() -> Vec<Container> {
    use ContainerState::{Exited, Restarting, Running};
    let make = |project, service, image: &str, state, minutes| Container {
        image: image.into(),
        started_at: Some(OffsetDateTime::now_utc() - time::Duration::minutes(minutes)),
        ..container(project, service, state)
    };
    let mut web = make(SHOP, "web", "bookshop-web:dev", Running, 190);
    web.ports = port(3000, 3000);
    let mut api = make(SHOP, "api", "bookshop-api:dev", Running, 190);
    api.ports = port(8080, 8080);
    api.networks = vec!["bookshop_default".into()];
    api.mounts = vec![Mount {
        kind: MountKind::Volume,
        name: Some("bookshop_uploads".into()),
        source: "/v".into(),
        destination: "/app/uploads".into(),
        writable: true,
    }];
    let mut sick = make(Some(WISHLIST), "api", "bookshop-api:wishlist", Running, 42);
    sick.health = Some(Health::Unhealthy);
    vec![
        web,
        api,
        make(SHOP, "db", "postgres:18", Running, 191),
        make(SHOP, "mailer", "bookshop-mailer:dev", Restarting, 12),
        make(Some(WISHLIST), "web", "bookshop-web:wishlist", Running, 42),
        sick,
        make(
            Some("weather-station"),
            "collector",
            "collector:2.1",
            Running,
            4400,
        ),
        make(
            Some("weather-station"),
            "charts",
            "charts:2.1",
            Running,
            4400,
        ),
        make(
            Some("photo-wall"),
            "gallery",
            "gallery:latest",
            Exited,
            9000,
        ),
    ]
}

pub(crate) fn known() -> Vec<KnownProject> {
    ["bookshop", WISHLIST, "weather-station", "photo-wall"]
        .map(common::known_project)
        .into()
}

pub(crate) fn resources() -> BTreeMap<ResourceKind, Vec<Resource>> {
    use ResourceKind::{Image, Network, Volume};
    use ResourceStatus::{InUse, LikelyData, Rebuildable, Unknown, Unused};
    let api = &["bookshop-api-1"];
    let volumes = vec![
        resource(Volume, UNNAMED, "", Unknown, &[]),
        resource(
            Volume,
            "bookshop_node_modules",
            "bookshop",
            Rebuildable,
            &[],
        ),
        resource(Volume, "bookshop_old_db", "bookshop", LikelyData, &[]),
        resource(Volume, "bookshop_uploads", "bookshop", InUse, api),
        resource(Volume, "photo-wall-venv", "photo-wall", Rebuildable, &[]),
        resource(Volume, "wishlist_node_modules", WISHLIST, Rebuildable, &[]),
    ];
    let images = vec![
        resource(Image, "bookshop-api:dev", "bookshop", InUse, api),
        resource(Image, "gallery:latest", "photo-wall", Unused, &[]),
    ];
    let networks = vec![resource(
        Network,
        "bookshop_default",
        "bookshop",
        InUse,
        api,
    )];
    [(Volume, volumes), (Image, images), (Network, networks)].into()
}

/// Each container has its own load, as real ones do.
pub(crate) fn reading(id: &str, second: u32) -> Reading {
    let (cpu, megabytes) = match id {
        "id-bookshop-web-1" => (6.4, 182),
        "id-bookshop-api-1" => (14.0, 318),
        "id-bookshop-db-1" => (2.1, 96),
        "id-weather-station-collector-1" => (0.8, 41),
        "id-weather-station-charts-1" => (1.3, 74),
        _ => (3.7, 205),
    };
    let wave = f64::from(second * 7 % 11) * cpu / 16.;
    common::reading(id, cpu + wave, megabytes + u64::from(second / 4))
}

pub(crate) fn log() -> [LogUpdate; 3] {
    let ended = Ended {
        exit_code: Some(1),
        ran_for: Some(Duration::from_secs(4)),
        at: None,
        restarting: true,
    };
    [
        common::lines(&[
            "\u{1b}[32mINFO\u{1b}[0m  bookshop api, starting on port 8080",
            "\u{1b}[33mWARN\u{1b}[0m  waiting for the database",
            "\u{1b}[1;31mERROR\u{1b}[0m connection refused: db:5432",
        ]),
        LogUpdate::Ended(ended),
        common::lines(&[
            "\u{1b}[32mINFO\u{1b}[0m  bookshop api, starting on port 8080",
            "\u{1b}[32mINFO\u{1b}[0m  connected to db:5432",
            "\u{1b}[36mGET\u{1b}[0m  /books?sort=new 200 14 ms",
            "\u{1b}[36mGET\u{1b}[0m  /books/1284 200 6 ms",
            "\u{1b}[35mPOST\u{1b}[0m /basket 201 21 ms",
            "\u{1b}[36mGET\u{1b}[0m  /covers/1284.webp 200 3 ms",
            "\u{1b}[33mWARN\u{1b}[0m  slow query, 412 ms: search \"atlas\"",
            "\u{1b}[36mGET\u{1b}[0m  /books?q=atlas 200 431 ms",
            "\u{1b}[35mPOST\u{1b}[0m /orders 201 38 ms",
            "\u{1b}[36mGET\u{1b}[0m  /health 200 1 ms",
        ]),
    ]
}
