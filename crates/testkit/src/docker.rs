use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::broadcast,
    task::{JoinHandle, JoinSet},
};

/// One entry of Docker's container list. Its ID and name are both `id`. Change it as needed.
#[must_use]
pub fn container(id: &str, state: &str) -> Value {
    json!({
        "Id": id, "Names": [format!("/{id}")], "Image": "test:1", "ImageID": "sha256:1",
        "State": state, "Status": "", "Labels": {}, "Ports": [], "Mounts": [],
        "NetworkSettings": { "Networks": {} },
    })
}

#[derive(Debug)]
struct Shared {
    containers: Mutex<Vec<Value>>,
    events: broadcast::Sender<String>,
    hanging: AtomicBool,
    lists: AtomicUsize,
    inspects: AtomicUsize,
}

/// The parts of the Docker API that the engine uses, on a Unix socket. Dropping it closes every
/// connection, as when the virtual machine stops.
#[derive(Debug)]
pub struct FakeDocker {
    shared: Arc<Shared>,
    task: JoinHandle<()>,
    socket: PathBuf,
}

impl FakeDocker {
    #[must_use]
    pub fn start(socket: &Path) -> Self {
        let listener = UnixListener::bind(socket).unwrap();
        let shared = Arc::new(Shared {
            containers: Mutex::default(),
            events: broadcast::channel(4096).0,
            hanging: AtomicBool::new(false),
            lists: AtomicUsize::new(0),
            inspects: AtomicUsize::new(0),
        });
        let state = Arc::clone(&shared);
        let task = tokio::spawn(async move {
            // Dropped with this task, which ends the connections too.
            let mut connections = JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                connections.spawn(answer(stream, Arc::clone(&state)));
                while connections.try_join_next().is_some() {}
            }
        });
        Self {
            shared,
            task,
            socket: socket.to_path_buf(),
        }
    }

    pub fn set(&self, containers: &[Value]) {
        *self.shared.containers.lock().unwrap() = containers.to_vec();
    }

    /// Sends a container event to everyone listening.
    pub fn event(&self, id: &str, action: &str) {
        let event = json!({
            "Type": "container", "Action": action, "scope": "local",
            "Actor": { "ID": id, "Attributes": {} }, "time": 1, "timeNano": 1,
        });
        // Nobody listening is fine, as with Docker.
        drop(self.shared.events.send(event.to_string()));
    }

    /// Accept requests from now on, but never answer.
    pub fn hang(&self) {
        self.shared.hanging.store(true, SeqCst);
    }

    #[must_use]
    pub fn lists(&self) -> usize {
        self.shared.lists.load(SeqCst)
    }

    #[must_use]
    pub fn inspects(&self) -> usize {
        self.shared.inspects.load(SeqCst)
    }

    /// Open event streams.
    #[must_use]
    pub fn listeners(&self) -> usize {
        self.shared.events.receiver_count()
    }

    pub async fn wait_for_listener(&self) {
        self.wait(|count| count > 0).await;
    }

    pub async fn wait_for_no_listener(&self) {
        self.wait(|count| count == 0).await;
    }

    async fn wait(&self, done: impl Fn(usize) -> bool) {
        let wait = async {
            while !done(self.listeners()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), wait)
            .await
            .unwrap();
    }
}

impl Drop for FakeDocker {
    fn drop(&mut self) {
        self.task.abort();
        drop(std::fs::remove_file(&self.socket));
    }
}

/// Answers one request, then closes the connection.
async fn answer(mut stream: UnixStream, shared: Arc<Shared>) {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        match stream.read_u8().await {
            Ok(byte) => request.push(byte),
            Err(_closed) => return,
        }
    }
    if shared.hanging.load(SeqCst) {
        std::future::pending::<()>().await;
    }
    let request = String::from_utf8_lossy(&request).into_owned();
    let target = request.split(' ').nth(1).unwrap_or_default();
    let path = target.split('?').next().unwrap_or_default();
    // Requests start with the API version, as in `/v1.50/containers/json`.
    let path = path
        .strip_prefix("/v")
        .filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        .and_then(|rest| rest.split_once('/'))
        .map_or(path.trim_start_matches('/'), |(_, rest)| rest);

    let (status, body) = match path.split('/').collect::<Vec<_>>()[..] {
        ["_ping"] => (200, "OK".to_owned()),
        ["version"] => (
            200,
            json!({ "ApiVersion": "1.50", "MinAPIVersion": "1.24" }).to_string(),
        ),
        ["events"] => return send_events(stream, &shared).await,
        ["containers", "json"] => {
            shared.lists.fetch_add(1, SeqCst);
            (
                200,
                Value::Array(shared.containers.lock().unwrap().clone()).to_string(),
            )
        }
        ["containers", id, "json"] => {
            shared.inspects.fetch_add(1, SeqCst);
            inspect(&shared, id)
        }
        _ => (
            404,
            json!({ "message": format!("no such path: {path}") }).to_string(),
        ),
    };
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    // The client may be gone already.
    drop(stream.write_all((head + &body).as_bytes()).await);
}

fn inspect(shared: &Shared, id: &str) -> (u16, String) {
    let containers = shared.containers.lock().unwrap();
    let Some(found) = containers.iter().find(|container| container["Id"] == id) else {
        return (
            404,
            json!({ "message": format!("No such container: {id}") }).to_string(),
        );
    };
    let body = json!({
        "Id": id, "RestartCount": 0,
        "State": {
            "Status": found["State"], "ExitCode": 1,
            "StartedAt": "2026-01-01T10:00:00.5Z", "FinishedAt": "0001-01-01T00:00:00Z",
        },
    });
    (200, body.to_string())
}

async fn send_events(mut stream: UnixStream, shared: &Shared) {
    let mut events = shared.events.subscribe();
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n";
    if stream.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    let mut unused = [0; 1];
    loop {
        tokio::select! {
            event = events.recv() => {
                let Ok(event) = event else { return };
                if stream.write_all((event + "\n").as_bytes()).await.is_err() {
                    return;
                }
            }
            // The client sends nothing more, so this ends when it closes the connection.
            _ = stream.read(&mut unused) => return,
        }
    }
}
