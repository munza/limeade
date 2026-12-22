//! Where the window gets its data. The engine runs on Tokio threads; GPUI only reads channels.

use std::io;

use engine::{Engine, Snapshot, Watch};
use tokio::{runtime::Runtime, sync::watch};

#[derive(Debug)]
pub struct Source {
    pub engine: Engine,
    pub snapshots: watch::Receiver<Snapshot>,
    watch: Option<Watch>,
    // Last, so that the watch ends before its runtime.
    _runtime: Option<Runtime>,
}

impl Source {
    pub fn live(engine: Engine, profile: &str) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("engine")
            .enable_all()
            .build()?;
        let watch = {
            let _inside = runtime.enter();
            engine.watch(profile)
        };
        let snapshots = watch.snapshots();
        Ok(Self {
            engine,
            snapshots,
            watch: Some(watch),
            _runtime: Some(runtime),
        })
    }

    /// Shows what a test sends.
    #[must_use]
    pub fn fixed(engine: Engine, snapshots: watch::Receiver<Snapshot>) -> Self {
        Self {
            engine,
            snapshots,
            watch: None,
            _runtime: None,
        }
    }

    pub fn retry_now(&self) {
        if let Some(watch) = &self.watch {
            watch.retry_now();
        }
    }
}
