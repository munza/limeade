//! Where the window gets its data. The engine runs on Tokio threads; GPUI only reads channels.

use std::{fmt, future::Future, io, pin::Pin};

use engine::{ContainerDetails, Engine, EngineError, Snapshot, Watch};
use tokio::{runtime::Runtime, sync::watch};

pub type Answer<T> = Pin<Box<dyn Future<Output = Result<T, EngineError>>>>;
type FixedDetails = Box<dyn Fn(&str) -> Result<ContainerDetails, EngineError>>;

pub struct Source {
    pub engine: Engine,
    pub snapshots: watch::Receiver<Snapshot>,
    from: From,
}

enum From {
    /// The watch comes first, so that it ends before its runtime.
    Live(Watch, Runtime),
    Fixed(FixedDetails),
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source")
            .field("engine", &self.engine)
            .finish_non_exhaustive()
    }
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
        Ok(Self {
            engine,
            snapshots: watch.snapshots(),
            from: From::Live(watch, runtime),
        })
    }

    /// Shows what a test sends.
    pub fn fixed(
        engine: Engine,
        snapshots: watch::Receiver<Snapshot>,
        details: impl Fn(&str) -> Result<ContainerDetails, EngineError> + 'static,
    ) -> Self {
        Self {
            engine,
            snapshots,
            from: From::Fixed(Box::new(details)),
        }
    }

    pub fn retry_now(&self) {
        if let From::Live(watch, _) = &self.from {
            watch.retry_now();
        }
    }

    pub fn details(&self, id: &str) -> Answer<ContainerDetails> {
        match &self.from {
            From::Fixed(details) => Box::pin(std::future::ready(details(id))),
            From::Live(watch, runtime) => {
                let client = watch.client();
                let id = id.to_owned();
                let task = runtime.spawn(async move { client?.details(&id).await });
                Box::pin(async move { task.await.unwrap_or_else(|_| Err(EngineError::stopped())) })
            }
        }
    }
}
