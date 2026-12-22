use std::{
    collections::HashMap,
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
    logs: Mutex<Vec<(u8, String)>>,
    /// `None` ends the streams, as when a container stops.
    new_logs: broadcast::Sender<Option<(u8, String)>>,
    runs: Mutex<HashMap<String, Value>>,
    stats_streams: AtomicUsize,
    unnamed: Mutex<Vec<String>>,
    failures: Mutex<HashMap<String, (u16, String)>>,
    changes: Mutex<Vec<String>>,
}

/// A value in every fake container's environment. It must never show up in any output.
pub const SECRET: &str = "marked-secret-value";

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
            logs: Mutex::default(),
            new_logs: broadcast::channel(4096).0,
            runs: Mutex::default(),
            stats_streams: AtomicUsize::new(0),
            unnamed: Mutex::default(),
            failures: Mutex::default(),
            changes: Mutex::default(),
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

    /// The log of every container: the stream (1 or 2) and the text of each piece.
    pub fn set_logs(&self, pieces: &[(u8, &str)]) {
        *self.shared.logs.lock().unwrap() = pieces
            .iter()
            .map(|(stream, text)| (*stream, (*text).to_owned()))
            .collect();
    }

    /// Writes to the log of every container, also to those who follow it.
    pub fn log(&self, stream: u8, text: &str) {
        let piece = (stream, text.to_owned());
        self.shared.logs.lock().unwrap().push(piece.clone());
        drop(self.shared.new_logs.send(Some(piece)));
    }

    /// Ends the log streams, as Docker does when a container stops.
    pub fn end_logs(&self) {
        drop(self.shared.new_logs.send(None));
    }

    /// What Docker says about a container's current or last run.
    pub fn set_run(&self, id: &str, state: Value) {
        self.shared
            .runs
            .lock()
            .unwrap()
            .insert(id.to_owned(), state);
    }

    /// Open log streams.
    #[must_use]
    pub fn log_streams(&self) -> usize {
        self.shared.new_logs.receiver_count()
    }

    /// Open streams of CPU and memory.
    #[must_use]
    pub fn stats_streams(&self) -> usize {
        self.shared.stats_streams.load(SeqCst)
    }

    /// Waits until this is true, for things that happen in the program under test.
    pub async fn until(&self, done: impl Fn(&Self) -> bool) {
        let wait = async {
            while !done(self) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .unwrap();
    }

    /// Volumes that Docker made because nobody named one.
    pub fn set_unnamed_volumes(&self, names: &[&str]) {
        *self.shared.unnamed.lock().unwrap() = names.iter().map(|n| (*n).to_owned()).collect();
    }

    /// Every action on this container fails with this status and message.
    pub fn fail(&self, id: &str, status: u16, message: &str) {
        let mut failures = self.shared.failures.lock().unwrap();
        failures.insert(id.to_owned(), (status, message.to_owned()));
    }

    /// The requests that change something, such as `POST containers/a/start`.
    #[must_use]
    pub fn changes(&self) -> Vec<String> {
        self.shared.changes.lock().unwrap().clone()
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
        // Only against a hang: a program that was just built can take seconds to start.
        tokio::time::timeout(Duration::from_secs(20), wait)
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
    let method = request.split(' ').next().unwrap_or_default();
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
        [
            "containers",
            id,
            action @ ("start" | "stop" | "restart" | "kill"),
        ] => change(&shared, method, id, action, ""),
        // Every container keeps running.
        ["containers", _, "wait"] => std::future::pending().await,
        ["containers", id] if method == "DELETE" => change(
            &shared,
            method,
            id,
            "",
            target.split_once('?').map_or("", |(_, q)| q),
        ),
        ["volumes"] => (200, volumes(&shared)),
        ["containers", _, "logs"] => {
            let follow = target.contains("follow=true");
            return send_logs(stream, &shared, follow).await;
        }
        ["containers", _, "stats"] => {
            let once = target.contains("stream=false");
            return send_stats(stream, &shared, once).await;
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

fn change(shared: &Shared, method: &str, id: &str, action: &str, query: &str) -> (u16, String) {
    let done = format!("{method} containers/{id} {action}{query}");
    shared.changes.lock().unwrap().push(done);
    if let Some((status, message)) = shared.failures.lock().unwrap().get(id) {
        return (*status, json!({ "message": message }).to_string());
    }
    let mut containers = shared.containers.lock().unwrap();
    match action {
        "" => containers.retain(|container| container["Id"] != id),
        _ => {
            for container in containers.iter_mut().filter(|c| c["Id"] == id) {
                let up = matches!(action, "start" | "restart");
                container["State"] = json!(if up { "running" } else { "exited" });
            }
        }
    }
    (204, String::new())
}

fn volumes(shared: &Shared) -> String {
    let unnamed = shared.unnamed.lock().unwrap();
    let volume = |name: &String| {
        json!({
            "Name": name, "Driver": "local", "Mountpoint": "/v", "Scope": "local", "Options": {},
            "Labels": { "com.docker.volume.anonymous": "" },
        })
    };
    json!({ "Volumes": unnamed.iter().map(volume).collect::<Vec<_>>(), "Warnings": [] }).to_string()
}

fn inspect(shared: &Shared, id: &str) -> (u16, String) {
    let containers = shared.containers.lock().unwrap();
    let Some(found) = containers.iter().find(|container| container["Id"] == id) else {
        return (
            404,
            json!({ "message": format!("No such container: {id}") }).to_string(),
        );
    };
    let state = shared
        .runs
        .lock()
        .unwrap()
        .get(id)
        .cloned()
        .unwrap_or_else(|| {
            json!({
                "Status": found["State"], "Running": found["State"] == "running", "ExitCode": 1,
                "StartedAt": "2026-01-01T10:00:00.5Z", "FinishedAt": "0001-01-01T00:00:00Z",
            })
        });
    let body = json!({
        "Id": id, "RestartCount": 0, "Path": "run", "Args": ["--fast"],
        "Config": { "Env": [format!("PASSWORD={SECRET}"), "PATH=/bin"], "Tty": false },
        "State": state,
    });
    (200, body.to_string())
}

/// Without a terminal, each piece has a header of 8 bytes: the stream, and the length.
fn frame((number, text): &(u8, String)) -> Vec<u8> {
    let mut frame = vec![*number, 0, 0, 0];
    frame.extend(u32::try_from(text.len()).unwrap().to_be_bytes());
    frame.extend(text.as_bytes());
    frame
}

async fn send_logs(mut stream: UnixStream, shared: &Shared, follow: bool) {
    let (old, mut new) = {
        // Together, so that no piece is missed or sent twice.
        let logs = shared.logs.lock().unwrap();
        let old: Vec<u8> = logs.iter().flat_map(frame).collect();
        (old, follow.then(|| shared.new_logs.subscribe()))
    };
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.docker.multiplexed-stream\r\nConnection: close\r\n\r\n";
    let mut answer = head.as_bytes().to_vec();
    answer.extend(old);
    if stream.write_all(&answer).await.is_err() {
        return;
    }
    let mut unused = [0; 1];
    while let Some(new) = &mut new {
        tokio::select! {
            piece = new.recv() => {
                let Ok(Some(piece)) = piece else { return };
                if stream.write_all(&frame(&piece)).await.is_err() {
                    return;
                }
            }
            _ = stream.read(&mut unused) => return,
        }
    }
}

/// Every container uses half of one of 2 cores, and 70 of 1000 bytes.
async fn send_stats(mut stream: UnixStream, shared: &Shared, once: bool) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n";
    if stream.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    shared.stats_streams.fetch_add(1, SeqCst);
    let mut unused = [0; 1];
    for round in 1_u64.. {
        // One clock for every request, as in Docker.
        let now = std::time::UNIX_EPOCH.elapsed().unwrap();
        let time = if once {
            u64::try_from(now.as_nanos()).unwrap()
        } else {
            round * 400
        };
        let stats = json!({
            "cpu_stats": {
                "cpu_usage": { "total_usage": time / 4 }, "system_cpu_usage": time, "online_cpus": 2,
            },
            "memory_stats": { "usage": 100, "limit": 1000, "stats": { "inactive_file": 30 } },
        });
        let sent = stream
            .write_all((stats.to_string() + "\n").as_bytes())
            .await;
        if once || sent.is_err() {
            break;
        }
        let pause = tokio::time::sleep(Duration::from_millis(20));
        tokio::select! {
            () = pause => {}
            _ = stream.read(&mut unused) => break,
        }
    }
    shared.stats_streams.fetch_sub(1, SeqCst);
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
