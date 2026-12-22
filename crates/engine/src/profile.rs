//! Starts, stops, creates and deletes profiles. Every safety rule about them is here.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde::Deserialize;
use tokio::{process::Command, sync::mpsc};

use crate::{
    Client, EngineError, ErrorCode, Host, Profile, Sizes, Target,
    colima::Colima,
    docker::Connection,
    lock::Lock,
    output, sizes,
    token::Token,
    watch::{self, Target as Where},
};

const READ_LOG_EVERY: Duration = Duration::from_millis(100);
/// Colima's own `restart` waits this long too: the machine is not quite gone when `stop` ends.
const BEFORE_RESTART: Duration = Duration::from_secs(3);
const CONNECT_TRIES: u32 = 5;

/// What goes on. A start has the first four, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Settings,
    /// Includes downloading Linux on the first start.
    Machine,
    Docker,
    Connect,
    Stop,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    Step(Step),
    /// A line of the log.
    Line(String),
    /// Always the last one.
    Ended(Result<(), EngineError>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Processor {
    Apple,
    /// Emulated on Apple silicon, so slower.
    Intel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProfile {
    pub name: String,
    pub sizes: Sizes,
    pub processor: Processor,
}

/// A change that stops containers, so it needs a plan first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileChange {
    Stop,
    Restart(Sizes),
    Delete(Data),
}

/// What happens to images, containers and volumes when a profile is deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Data {
    /// A new profile with the same name gets them back.
    Keep,
    /// Only with the profile's name as a person typed it.
    Delete { typed_name: String },
}

/// What a change would do. Show it, and pass its token back to do it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfilePlan {
    /// The containers that it stops. `None` when they could not be read.
    pub running: Option<Vec<Target>>,
    /// Only read for a delete.
    pub volumes: Option<Volumes>,
    /// Whether the data can outlive the profile. If not, a delete is of everything.
    pub can_keep_data: bool,
    pub token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volumes {
    pub count: usize,
    /// In bytes.
    pub size: Option<u64>,
}

#[derive(Debug)]
pub enum ProfileConfirmed {
    Started(mpsc::Receiver<Progress>),
    /// Something changed since the plan was shown, so nothing was done. This is the new plan.
    Changed(ProfilePlan),
}

/// A line of a menu of profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileOverview {
    pub profile: Profile,
    /// How many containers run. `None` when it is stopped or could not be read.
    pub running: Option<usize>,
}

/// One profile and its settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileInfo {
    pub profile: Profile,
    /// Sizes for the next start.
    pub waiting: Sizes,
    /// Of a profile that runs.
    pub socket: Option<PathBuf>,
    /// The only one cannot be deleted.
    pub is_only: bool,
}

impl NewProfile {
    /// Whether a new profile can have this name. Not whether it is still free.
    pub fn check_name(name: &str) -> Result<(), EngineError> {
        check_new_name(name)
    }
}

pub(crate) async fn overview(host: &Host) -> Result<Vec<ProfileOverview>, EngineError> {
    let all = Colima::new(host)?.list().await?;
    let read = all.into_iter().map(|profile| async move {
        let running = if profile.is_running() && profile.is_supported() {
            let snapshot = watch::read_once(host, &profile.name).await.ok();
            snapshot
                .filter(|snapshot| snapshot.state == crate::ProfileState::Connected)
                .map(|snapshot| {
                    let running = |c: &&crate::Container| c.state == crate::ContainerState::Running;
                    snapshot.containers.iter().filter(running).count()
                })
        } else {
            None
        };
        ProfileOverview { profile, running }
    });
    Ok(futures_util::future::join_all(read).await)
}

pub(crate) async fn info(host: &Host, name: &str) -> Result<ProfileInfo, EngineError> {
    let colima = Colima::new(host)?;
    let all = colima.list().await?;
    let is_only = all.len() == 1;
    let profile = all.into_iter().find(|profile| profile.name == name);
    let profile = profile.ok_or_else(|| watch::missing(name))?;
    let socket = if profile.is_running() {
        colima.socket(name).await.ok()
    } else {
        None
    };
    Ok(ProfileInfo {
        waiting: sizes::waiting(&host.files, name)?,
        profile,
        socket,
        is_only,
    })
}

/// The work on one profile, while its lock is held.
struct Work {
    host: Arc<Host>,
    profile: String,
    lock: Lock,
    log: PathBuf,
}

/// A profile's name also becomes a file name and an argument.
fn check_name(name: &str) -> Result<(), EngineError> {
    let mut letters = name.chars();
    let starts_well = letters.next().is_some_and(|c| c.is_ascii_alphanumeric());
    if starts_well && letters.all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Ok(());
    }
    Err(invalid_name(name))
}

fn invalid_name(name: &str) -> EngineError {
    EngineError::new(
        ErrorCode::InvalidName,
        format!("“{name}” cannot be a profile's name"),
    )
    .fix("Use lowercase letters, digits and dashes, starting with a letter or a digit")
}

/// Stricter than for a profile that exists. Colima drops a leading `colima-`, and takes `colima`
/// for `default`.
fn check_new_name(name: &str) -> Result<(), EngineError> {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    let taken = name == "colima" || name.starts_with("colima-");
    if name.starts_with('-') || name.is_empty() || !name.chars().all(allowed) || taken {
        return Err(invalid_name(name));
    }
    Ok(())
}

async fn find(host: &Host, name: &str) -> Result<Option<Profile>, EngineError> {
    let all = Colima::new(host)?.list().await?;
    Ok(all.into_iter().find(|profile| profile.name == name))
}

/// Fails when it does not exist.
async fn existing(host: &Host, name: &str) -> Result<Profile, EngineError> {
    find(host, name).await?.ok_or_else(|| watch::missing(name))
}

pub(crate) async fn start(
    host: &Arc<Host>,
    profile: &str,
    asked: Sizes,
    force_stop: bool,
) -> Result<mpsc::Receiver<Progress>, EngineError> {
    let work = Work::take(host, profile, "start")?;
    let found = find(host, profile).await?;
    if found.is_none() && profile != "default" {
        return Err(watch::missing(profile));
    }
    if found.as_ref().is_some_and(Profile::is_running) {
        if !asked.is_empty() {
            return Err(EngineError::new(
                ErrorCode::StillRunning,
                format!("{profile} is running, so its sizes cannot change now"),
            )
            .fix("Restart it with the new sizes"));
        }
        let (send, receive) = mpsc::channel(1);
        // Someone else started it. That is what was asked for.
        drop(send.try_send(Progress::Ended(Ok(()))));
        return Ok(receive);
    }
    let sizes = asked.or(sizes::waiting(&host.files, profile)?);
    sizes.check(found.as_ref())?;
    Ok(work.run(move |work, send| async move {
        if force_stop {
            work.colima(&["stop", "--force"], &[], "did not stop", &send)
                .await?;
        }
        work.start(&sizes.flags(), &send).await
    }))
}

pub(crate) async fn create(
    host: &Arc<Host>,
    new: NewProfile,
) -> Result<mpsc::Receiver<Progress>, EngineError> {
    check_new_name(&new.name)?;
    new.sizes.check(None)?;
    let work = Work::take(host, &new.name, "start")?;
    if find(host, &new.name).await?.is_some() {
        return Err(EngineError::new(
            ErrorCode::ProfileExists,
            format!("There is already a profile named {}", new.name),
        )
        .fix("Choose another name"));
    }
    let defaults = Sizes {
        cpus: Some(2),
        memory: Some(4),
        disk: Some(60),
    };
    let arch = match new.processor {
        Processor::Apple => "aarch64",
        Processor::Intel => "x86_64",
    };
    let mut flags = new.sizes.or(defaults).flags();
    // Otherwise the user's `docker` command would talk to the new profile from now on.
    flags.extend(["--arch", arch, "--activate=false"].map(str::to_owned));
    Ok(work.run(move |work, send| async move { work.start(&flags, &send).await }))
}

pub(crate) async fn plan(
    host: &Host,
    profile: &str,
    change: &ProfileChange,
) -> Result<ProfilePlan, EngineError> {
    check_name(profile)?;
    let all = Colima::new(host)?.list().await?;
    let found = all
        .iter()
        .find(|found| found.name == profile)
        .ok_or_else(|| watch::missing(profile))?;
    let deletes = matches!(change, ProfileChange::Delete(_));
    if deletes && all.len() == 1 {
        return Err(EngineError::new(
            ErrorCode::LastProfile,
            format!("{profile} is the only profile, so it cannot be deleted"),
        )
        .fix("Create another profile first"));
    }
    if *change == ProfileChange::Stop && found.status == "Stopped" {
        return Err(EngineError::new(
            ErrorCode::NotRunning,
            format!("{profile} is already stopped"),
        ));
    }
    if let ProfileChange::Restart(sizes) = change {
        sizes.check(Some(found))?;
    }
    let mut running = (!found.is_running()).then(Vec::new);
    let mut volumes = None;
    // A machine that does not answer can still be stopped, which is often why it is.
    if found.is_running()
        && let Ok(client) = Client::open(host, profile).await
    {
        let (containers, sizes) = tokio::join!(client.containers(), async {
            if deletes {
                client.connection.volumes().await.ok()
            } else {
                None
            }
        });
        running = containers.ok().map(|containers| {
            let up = containers.iter().filter(|container| container.is_up());
            up.map(Target::from).collect()
        });
        volumes = sizes;
    }
    let can_keep_data = keeps_data(&host.colima_home, profile);
    let mut token = Token::new(match change {
        ProfileChange::Stop => "stop profile",
        ProfileChange::Restart(_) => "restart profile",
        ProfileChange::Delete(Data::Keep) => "delete profile",
        ProfileChange::Delete(Data::Delete { .. }) => "delete profile and data",
    });
    token.add(profile);
    if let ProfileChange::Restart(sizes) = change {
        sizes.flags().iter().for_each(|flag| token.add(flag));
    }
    token.add(match (&running, found.is_running()) {
        (Some(_), true) => "running",
        (None, _) => "unreadable",
        (Some(_), false) => "stopped",
    });
    token.add(if can_keep_data {
        "separate disk"
    } else {
        "one disk"
    });
    let mut ids: Vec<&str> = running.iter().flatten().map(|c| c.id.as_str()).collect();
    ids.sort_unstable();
    ids.into_iter().for_each(|id| token.add(id));
    Ok(ProfilePlan {
        running,
        volumes,
        can_keep_data,
        token: token.finish(),
    })
}

pub(crate) async fn change(
    host: &Arc<Host>,
    profile: &str,
    change: ProfileChange,
    token: &str,
) -> Result<ProfileConfirmed, EngineError> {
    let work = Work::take(
        host,
        profile,
        match change {
            ProfileChange::Stop => "stop",
            ProfileChange::Restart(_) => "restart",
            ProfileChange::Delete(_) => "delete",
        },
    )?;
    let plan = plan(host, profile, &change).await?;
    // Before the token, so that the reason is clear.
    if let ProfileChange::Delete(data) = &change {
        check_data(profile, data, plan.can_keep_data)?;
    }
    if plan.token != token {
        return Ok(ProfileConfirmed::Changed(plan));
    }
    let waiting = sizes::waiting(&host.files, profile)?;
    Ok(ProfileConfirmed::Started(match change {
        ProfileChange::Stop => work.run(move |work, send| async move { work.stop(&send).await }),
        ProfileChange::Restart(sizes) => {
            let flags = sizes.or(waiting).flags();
            work.run(move |work, send| async move {
                work.stop(&send).await?;
                tokio::time::sleep(BEFORE_RESTART).await;
                work.start(&flags, &send).await
            })
        }
        ProfileChange::Delete(data) => work.run(move |work, send| async move {
            // Without `--force`, Colima waits for an answer that never comes.
            let mut flags = vec!["--force".to_owned()];
            if matches!(data, Data::Delete { .. }) {
                flags.push("--data".to_owned());
            }
            work.colima(&["delete"], &flags, "was not deleted", &send)
                .await?;
            sizes::save(&work.host.files, &work.profile, Sizes::default())
        }),
    }))
}

pub(crate) async fn save_sizes(
    host: &Host,
    profile: &str,
    sizes: Sizes,
) -> Result<(), EngineError> {
    let found = existing(host, profile).await?;
    sizes.check(Some(&found))?;
    sizes::save(&host.files, profile, sizes)
}

/// The one place that decides whether data may be deleted.
fn check_data(profile: &str, data: &Data, can_keep: bool) -> Result<(), EngineError> {
    let refused = |cause: String| {
        EngineError::new(ErrorCode::NameNeeded, "Nothing was deleted")
            .cause(cause)
            .fix("Type the profile's name to delete its data")
    };
    match data {
        Data::Keep if can_keep => Ok(()),
        Data::Keep => Err(refused(format!(
            "The data of {profile} is not on a disk of its own, so it cannot be kept"
        ))),
        Data::Delete { typed_name } if typed_name == profile => Ok(()),
        Data::Delete { .. } => Err(refused(format!("The name that was typed is not {profile}"))),
    }
}

/// Whether Colima put images, containers and volumes on a disk that a delete leaves alone. When in
/// doubt, no.
fn keeps_data(colima_home: &Path, profile: &str) -> bool {
    #[derive(Deserialize)]
    struct Store {
        #[serde(default)]
        disk_formatted: bool,
    }
    let id = match profile {
        "default" => "colima".to_owned(),
        other => format!("colima-{other}"),
    };
    let path = colima_home.join("_store").join(format!("{id}.json"));
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Store>(&text).ok())
        .is_some_and(|store| store.disk_formatted)
}

impl Work {
    fn take(host: &Arc<Host>, profile: &str, work: &str) -> Result<Self, EngineError> {
        check_name(profile)?;
        Ok(Self {
            lock: Lock::take(&host.files.join("locks"), profile, work)?,
            log: host
                .files
                .join("logs")
                .join(format!("profile-{profile}.log")),
            host: Arc::clone(host),
            profile: profile.to_owned(),
        })
    }

    /// Goes on when nobody listens any more, so that a profile is not left half started.
    fn run<F, R>(self, work: F) -> mpsc::Receiver<Progress>
    where
        F: FnOnce(Arc<Self>, mpsc::Sender<Progress>) -> R + Send + 'static,
        R: Future<Output = Result<(), EngineError>> + Send,
    {
        let (send, receive) = mpsc::channel(256);
        tokio::spawn(async move {
            let this = Arc::new(self);
            let result = work(Arc::clone(&this), send.clone()).await;
            // Free before the end is told: the listener may start the next change at once.
            drop(this);
            drop(send.send(Progress::Ended(result)).await);
        });
        receive
    }

    async fn stop(&self, send: &mpsc::Sender<Progress>) -> Result<(), EngineError> {
        self.colima(&["stop"], &[], "did not stop", send).await
    }

    async fn start(
        &self,
        flags: &[String],
        send: &mpsc::Sender<Progress>,
    ) -> Result<(), EngineError> {
        self.colima(&["start"], flags, "did not start", send)
            .await?;
        drop(send.send(Progress::Step(Step::Connect)).await);
        // It has them now, and saves them itself.
        sizes::save(&self.host.files, &self.profile, Sizes::default())?;
        self.connect().await
    }

    /// Colima says "done" when it is, but only an answer from Docker counts.
    async fn connect(&self) -> Result<(), EngineError> {
        let mut tries = 1;
        loop {
            let answer = match watch::target(&self.host, &self.profile).await? {
                Where::Socket(socket) => Connection::open(&socket).await.map(drop),
                Where::None(crate::ProfileState::Unsupported { .. }) => Ok(()),
                Where::None(state) => state.error(&self.profile).map_or(Ok(()), Err),
            };
            if answer.is_ok() || tries == CONNECT_TRIES {
                return answer;
            }
            tries += 1;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Runs Colima to its end. It writes to a file and not to us: a Go program dies when its output
    /// cannot be written any more, and it has to survive this program.
    async fn colima(
        &self,
        command: &[&str],
        flags: &[String],
        failed: &str,
        send: &mpsc::Sender<Progress>,
    ) -> Result<(), EngineError> {
        let what = format!("{} {failed}", self.profile);
        let own = |error: &io::Error| {
            EngineError::new(ErrorCode::ColimaFailed, what.clone()).cause(error.to_string())
        };
        let program = Colima::new(&self.host)?.program();
        let (mut log, mut child) = self.spawn(program, command, flags).map_err(|e| own(&e))?;
        let mut tail = Tail::default();
        let ended = loop {
            let ended = tokio::select! {
                ended = child.wait() => Some(ended.map_err(|error| own(&error))?),
                () = tokio::time::sleep(READ_LOG_EVERY) => None,
            };
            for line in tail
                .read(&mut log, ended.is_some())
                .map_err(|error| own(&error))?
            {
                if let Some(step) = output::step(&line) {
                    drop(send.send(Progress::Step(step)).await);
                }
                drop(send.send(Progress::Line(line)).await);
            }
            if let Some(ended) = ended {
                break ended;
            }
        };
        if ended.success() {
            return Ok(());
        }
        Err(output::known_failure(&what, &tail.text).unwrap_or_else(|| {
            let cause = output::last_error(&tail.text);
            EngineError::new(ErrorCode::ColimaFailed, what)
                .cause(cause.unwrap_or_else(|| format!("Colima ended with {ended}")))
                .fix("Read its log, then try again")
                .raw(tail.text)
        }))
    }

    fn spawn(
        &self,
        program: &Path,
        command: &[&str],
        flags: &[String],
    ) -> io::Result<(File, tokio::process::Child)> {
        if let Some(folder) = self.log.parent() {
            fs::create_dir_all(folder)?;
        }
        let write = File::create(&self.log)?;
        let log = File::open(&self.log)?;
        let child = Command::new(program)
            .args(command)
            .args(["--profile", &self.profile])
            .args(flags)
            .env("PATH", &self.host.path)
            .env("COLIMA_HOME", &self.host.colima_home)
            .env_remove("DOCKER_CONTEXT")
            .env_remove("DOCKER_HOST")
            .stdin(self.lock.share()?)
            .stdout(write.try_clone()?)
            .stderr(write)
            // Closing a terminal or pressing ⌃C there must not end it halfway.
            .process_group(0)
            .spawn()?;
        Ok((log, child))
    }
}

/// Reads whole lines from a file that grows.
#[derive(Default)]
struct Tail {
    text: String,
    rest: Vec<u8>,
}

impl Tail {
    fn read(&mut self, log: &mut File, last: bool) -> io::Result<Vec<String>> {
        log.read_to_end(&mut self.rest)?;
        let whole = if last {
            self.rest.len()
        } else {
            self.rest
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |end| end + 1)
        };
        let new: Vec<u8> = self.rest.drain(..whole).collect();
        let new = String::from_utf8_lossy(&new);
        self.text.push_str(&new);
        // A progress bar goes back to the start of its line. Its last state counts.
        let lines = new
            .lines()
            .map(|line| line.rsplit('\r').next().unwrap_or(line));
        Ok(lines.map(str::to_owned).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_goes_only_with_its_name() {
        let typed = |name: &str| Data::Delete {
            typed_name: name.into(),
        };
        assert!(check_data("work", &Data::Keep, true).is_ok());
        assert!(check_data("work", &typed("work"), false).is_ok());
        for (data, can_keep) in [
            (Data::Keep, false),
            (typed(""), true),
            (typed("Work"), true),
            (typed("work "), false),
        ] {
            let error = check_data("work", &data, can_keep).unwrap_err();
            assert_eq!(error.code, ErrorCode::NameNeeded, "{data:?}");
        }
    }

    #[test]
    fn data_is_kept_only_when_colima_says_so() {
        let home = tempfile::tempdir().unwrap();
        let store = home.path().join("_store");
        fs::create_dir_all(&store).unwrap();
        let keeps = |file: &str, text: &str, profile: &str| {
            fs::write(store.join(file), text).unwrap();
            keeps_data(home.path(), profile)
        };
        assert!(!keeps_data(home.path(), "none"));
        assert!(keeps(
            "colima.json",
            r#"{"disk_formatted": true}"#,
            "default"
        ));
        assert!(keeps("colima-a.json", r#"{"disk_formatted": true}"#, "a"));
        for text in [
            r#"{"disk_formatted": false}"#,
            "{}",
            "",
            "[]",
            r#"{"disk_formatted": "yes"}"#,
        ] {
            assert!(!keeps("colima-a.json", text, "a"), "{text}");
        }
    }

    #[test]
    fn names() {
        for name in ["default", "work-2", "Old_One", "a.b"] {
            assert!(check_name(name).is_ok(), "{name}");
        }
        for name in ["", "-f", "../x", "a/b", "a b", ".x"] {
            assert!(check_name(name).is_err(), "{name}");
        }
        assert!(check_new_name("work-2").is_ok() && check_new_name("2").is_ok());
        for name in ["", "Work", "a_b", "-a", "colima", "colima-a", "é"] {
            assert!(check_new_name(name).is_err(), "{name}");
        }
    }

    async fn ended(mut progress: mpsc::Receiver<Progress>) -> Result<(), EngineError> {
        loop {
            if let Progress::Ended(result) = progress.recv().await.unwrap() {
                return result;
            }
        }
    }

    #[tokio::test]
    async fn colima_is_told_to_delete_data_only_after_the_name() {
        let colima = testkit::FakeColima::new();
        colima.profiles(&[("a", "Stopped"), ("b", "Stopped"), ("c", "Stopped")]);
        colima.file("vm/_store/colima-a.json", r#"{"disk_formatted": true}"#);
        colima.file("vm/_store/colima-b.json", r#"{"disk_formatted": true}"#);
        let config = crate::Config {
            colima: Some(colima.program()),
            colima_home: Some(colima.home().join("vm")),
            ..crate::Config::default()
        };
        let env = crate::HostEnv {
            home: colima.home(),
            path: None,
            colima_home: None,
        };
        let host = Arc::new(Host::find(&config, &env));
        let delete = async |profile: &str, data: Data| {
            let wanted = ProfileChange::Delete(data);
            let plan = plan(&host, profile, &wanted).await.unwrap();
            match change(&host, profile, wanted, &plan.token).await? {
                ProfileConfirmed::Started(progress) => ended(progress).await,
                ProfileConfirmed::Changed(_) => panic!("nothing changed"),
            }
        };
        let typed = |name: &str| Data::Delete {
            typed_name: name.into(),
        };

        let error = delete("a", typed("b")).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::NameNeeded);
        let error = delete("c", Data::Keep).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::NameNeeded, "it could not be kept");
        assert!(colima.calls().is_empty());

        // The token of one choice is no agreement to the other.
        let keep = plan(&host, "a", &ProfileChange::Delete(Data::Keep))
            .await
            .unwrap();
        let other = ProfileChange::Delete(typed("a"));
        let answer = change(&host, "a", other, &keep.token).await.unwrap();
        assert!(matches!(answer, ProfileConfirmed::Changed(_)));
        assert!(colima.calls().is_empty());

        delete("a", Data::Keep).await.unwrap();
        delete("b", typed("b")).await.unwrap();
        assert_eq!(
            colima.calls(),
            [
                "delete --profile a --force",
                "delete --profile b --force --data"
            ]
        );
    }

    #[tokio::test]
    async fn reads_a_profile_with_what_waits_for_it() {
        let colima = testkit::FakeColima::new();
        colima.profiles(&[("a", "Stopped"), ("b", "Stopped")]);
        let config = crate::Config {
            colima: Some(colima.program()),
            ..crate::Config::default()
        };
        let env = crate::HostEnv {
            home: colima.home(),
            path: None,
            colima_home: None,
        };
        let host = Host::find(&config, &env);
        let sizes = Sizes {
            cpus: Some(4),
            ..Sizes::default()
        };
        save_sizes(&host, "a", sizes).await.unwrap();
        let read = info(&host, "a").await.unwrap();
        assert_eq!((read.waiting, read.is_only), (sizes, false));
        assert_eq!(read.socket, None, "it does not run");
        let all = overview(&host).await.unwrap();
        assert!(all.iter().all(|one| one.running.is_none()));
        colima.profiles(&[("b", "Stopped")]);
        assert!(info(&host, "b").await.unwrap().is_only);
        let error = info(&host, "a").await.unwrap_err();
        assert_eq!(error.code, ErrorCode::NoSuchProfile);
        assert!(colima.calls().is_empty());
    }
}
