//! A fake Docker API and a fake `colima` program, for tests.
#![expect(
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    reason = "only used by tests, where a panic is the report"
)]

mod colima;
mod docker;
mod tools;

pub use colima::FakeColima;
pub use docker::{FakeDocker, SECRET, container, image, network, volume};
pub use serde_json::{Value, json};
pub use tools::FakeTools;
