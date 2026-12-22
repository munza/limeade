//! Where the window gets its data and sends its commands. The engine runs on Tokio threads; GPUI
//! only reads channels.

use std::{fmt, future::Future, io, pin::Pin};

use engine::{
    Action, Client, Confirmed, ContainerDetails, Engine, EngineError, LogUpdate, Outcome, Plan,
    Reading, Snapshot, Target, Watch,
};
use futures_util::StreamExt;
use tokio::{
    runtime::Runtime,
    sync::{mpsc, watch},
};

const FIRST_LINES: usize = 1_000;

pub type Answer<T> = Pin<Box<dyn Future<Output = Result<T, EngineError>>>>;

/// What the window asks of the engine. Tests answer in its place.
pub trait Backend {
    fn retry_now(&self);
    fn details(&self, id: &str) -> Answer<ContainerDetails>;
    /// One outcome per target, as each finishes. The channel closes after the last.
    fn act(&self, action: Action, targets: Vec<Target>) -> mpsc::Receiver<Outcome>;
    /// A container's log, from its last 1,000 lines on. Dropping the receiver closes it.
    fn follow(&self, id: &str) -> mpsc::Receiver<Result<LogUpdate, EngineError>>;
    /// CPU and memory of running containers. Dropping the receiver closes the streams.
    fn stats(&self, ids: Vec<String>) -> mpsc::Receiver<Reading>;
    fn plan_removal(&self, ids: Vec<String>) -> Answer<Plan>;
    fn remove(&self, ids: Vec<String>, token: String) -> Answer<Confirmed>;
}

pub struct Source {
    pub engine: Engine,
    pub snapshots: watch::Receiver<Snapshot>,
    pub backend: Box<dyn Backend>,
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
            backend: Box::new(Live { watch, runtime }),
        })
    }
}

/// The watch comes first, so that it ends before its runtime.
struct Live {
    watch: Watch,
    runtime: Runtime,
}

impl Live {
    fn ask<T, F>(&self, ask: impl FnOnce(Client) -> F + Send + 'static) -> Answer<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, EngineError>> + Send,
    {
        let client = self.watch.client();
        let task = self.runtime.spawn(async move { ask(client?).await });
        Box::pin(async move { task.await.unwrap_or_else(|_| Err(EngineError::stopped())) })
    }
}

impl Backend for Live {
    fn retry_now(&self) {
        self.watch.retry_now();
    }

    fn details(&self, id: &str) -> Answer<ContainerDetails> {
        let id = id.to_owned();
        self.ask(async move |client: Client| client.details(&id).await)
    }

    fn act(&self, action: Action, targets: Vec<Target>) -> mpsc::Receiver<Outcome> {
        let (send, receive) = mpsc::channel(16);
        let client = self.watch.client();
        self.runtime.spawn(async move {
            let client = match client {
                Ok(client) => client,
                Err(error) => {
                    for target in targets {
                        let result = Err(error.clone());
                        // The window is gone when nobody listens.
                        if send.send(Outcome { target, result }).await.is_err() {
                            return;
                        }
                    }
                    return;
                }
            };
            let mut outcomes = std::pin::pin!(client.act(action, targets));
            let mut listening = true;
            // Goes on without a window, so that a group is not left half done.
            while let Some(outcome) = outcomes.next().await {
                listening = listening && send.send(outcome).await.is_ok();
            }
        });
        receive
    }

    fn follow(&self, id: &str) -> mpsc::Receiver<Result<LogUpdate, EngineError>> {
        let _inside = self.runtime.enter();
        match self.watch.client() {
            Ok(client) => client.follow(id, FIRST_LINES),
            Err(error) => {
                let (send, receive) = mpsc::channel(1);
                if send.try_send(Err(error)).is_err() {
                    tracing::debug!("a new channel took nothing");
                }
                receive
            }
        }
    }

    fn stats(&self, ids: Vec<String>) -> mpsc::Receiver<Reading> {
        let _inside = self.runtime.enter();
        match self.watch.client() {
            Ok(client) => client.stats(ids),
            // Closed at once. The next connection asks again.
            Err(_not_connected) => mpsc::channel(1).1,
        }
    }

    fn plan_removal(&self, ids: Vec<String>) -> Answer<Plan> {
        self.ask(async move |client: Client| client.plan_removal(&ids).await)
    }

    fn remove(&self, ids: Vec<String>, token: String) -> Answer<Confirmed> {
        self.ask(async move |client: Client| client.remove(&ids, &token).await)
    }
}
