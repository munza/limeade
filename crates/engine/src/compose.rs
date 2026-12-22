//! Brings Compose projects up and down with `docker compose`. Every safety rule about it is here.

use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use tokio::sync::mpsc;

use crate::{
    Client, Container, EngineError, ErrorCode, Host, KnownProject, Plan, Target, Tool, ToolState,
    colima::Colima,
    docker::known_cause,
    known,
    lock::Lock,
    output,
    run::{Cancel, Job},
    token::Token,
    tools,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposeProgress {
    /// A line of Compose's output, without colour.
    Line(String),
    /// Always the last one.
    Ended(ComposeEnd),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposeEnd {
    pub result: Result<(), EngineError>,
    /// What went on without something it may need, such as a variable that is not set.
    pub warnings: Vec<String>,
}

/// An `up` or `down` that goes on.
#[derive(Debug)]
pub struct ComposeRun {
    pub progress: mpsc::Receiver<ComposeProgress>,
    pub cancel: Cancel,
}

#[derive(Debug)]
pub enum DownConfirmed {
    Started(ComposeRun),
    /// Something changed since the plan was shown, so nothing was done. This is the new plan.
    Changed(Plan),
}

/// Never recreates or removes more than the files ask for: no other flags go in here.
fn up_args(project: &KnownProject) -> Vec<String> {
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let mut args = start(&project.name);
    if let Some(folder) = folder(project) {
        args.extend(["--project-directory".into(), text(&folder)]);
    }
    for file in &project.compose.config_files {
        args.extend(["-f".into(), text(file)]);
    }
    for file in &project.compose.environment_files {
        args.extend(["--env-file".into(), text(file)]);
    }
    args.extend(["up".into(), "-d".into()]);
    args
}

/// Without a file, Compose goes by the labels, so it finds what is there also when the file
/// changed. There is no way here to ask for volumes or images to go.
fn down_args(project: &str) -> Vec<String> {
    let mut args = start(project);
    args.push("down".into());
    args
}

fn start(project: &str) -> Vec<String> {
    ["compose", "--progress", "plain", "-p", project]
        .map(str::to_owned)
        .into()
}

fn folder(project: &KnownProject) -> Option<PathBuf> {
    let compose = &project.compose;
    compose.working_dir.clone().or_else(|| {
        let file = compose.config_files.first()?;
        file.parent().map(Path::to_path_buf)
    })
}

pub(crate) async fn up(
    host: &Arc<Host>,
    client: &Client,
    project: &str,
) -> Result<ComposeRun, EngineError> {
    let work = Work::take(host, client, project, "up").await?;
    let containers = client.containers().await?;
    // From now on also known after the next `down`.
    known::projects(&host.files, client, &containers).await?;
    let found = known::find(&host.files, &client.profile, &containers, project)?;
    if let Some(missing) = found.missing.first() {
        return Err(EngineError::new(
            ErrorCode::FileMissing,
            format!("{project} cannot be brought up"),
        )
        .cause(format!("{} is missing", missing.display()))
        .fix("Put it back, or bring the project up in a terminal"));
    }
    Ok(work.run(up_args(&found), folder(&found)))
}

pub(crate) async fn plan_down(client: &Client, project: &str) -> Result<Plan, EngineError> {
    let (containers, unnamed) =
        tokio::join!(client.containers(), client.connection.unnamed_volumes());
    plan(&client.profile, project, &containers?, &unnamed?)
}

fn plan(
    profile: &str,
    project: &str,
    containers: &[Container],
    unnamed: &HashSet<String>,
) -> Result<Plan, EngineError> {
    let mut own: Vec<_> = containers
        .iter()
        .filter(|container| container.project.as_deref() == Some(project))
        .collect();
    if own.is_empty() {
        return Err(EngineError::new(
            ErrorCode::NoSuchProject,
            format!("{project} has no containers"),
        )
        .fix("List the projects to see their names"));
    }
    own.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    let mut token = Token::new("compose down");
    token.add(profile);
    token.add(project);
    let mut warnings = Vec::new();
    for container in &own {
        let volumes: BTreeSet<_> = container
            .mounts
            .iter()
            .filter_map(|mount| mount.name.as_deref())
            .filter(|name| unnamed.contains(*name))
            .collect();
        token.add(&container.id);
        token.add(&volumes.len().to_string());
        volumes.iter().for_each(|volume| token.add(volume));
        if !volumes.is_empty() {
            warnings.push(format!(
                "{} keeps data in an unnamed volume. The volume stays, but the container will \
                 start empty next time.",
                container.name
            ));
        }
    }
    Ok(Plan {
        items: own.into_iter().map(Target::from).collect(),
        warnings,
        token: token.finish(),
        type_name: None,
    })
}

pub(crate) async fn down(
    host: &Arc<Host>,
    client: &Client,
    project: &str,
    token: &str,
) -> Result<DownConfirmed, EngineError> {
    let work = Work::take(host, client, project, "down").await?;
    let containers = client.containers().await?;
    // The last moment that the containers can tell where the files are.
    known::projects(&host.files, client, &containers).await?;
    let plan = plan_down(client, project).await?;
    if plan.token != token {
        return Ok(DownConfirmed::Changed(plan));
    }
    // Not where this program was started: Compose would take a file it finds there.
    let run = work.run(down_args(project), Some("/".into()));
    Ok(DownConfirmed::Started(run))
}

/// The work on one project, while its lock is held.
struct Work {
    host: Arc<Host>,
    docker: PathBuf,
    socket: PathBuf,
    project: String,
    /// `up` or `down`.
    kind: &'static str,
    lock: Lock,
    log: PathBuf,
}

impl Work {
    async fn take(
        host: &Arc<Host>,
        client: &Client,
        project: &str,
        kind: &'static str,
    ) -> Result<Self, EngineError> {
        let profile = &client.profile;
        if !known::is_name(project) {
            return Err(EngineError::no_such_project(project));
        }
        let lock = Lock::project(&host.files.join("locks"), profile, project, kind)?;
        let missing = |what: &str, formula: &str| {
            EngineError::new(ErrorCode::ToolMissing, format!("{what} was not found"))
                .fix(format!("Install it with `brew install {formula}`"))
        };
        let docker = host.docker.clone();
        let docker = docker.ok_or_else(|| missing("Docker's command line", "docker"))?;
        let colima = Colima::new(host)?;
        let compose = tools::state(Tool::Compose, host, host.check_timeout);
        let (socket, compose) = tokio::join!(colima.socket(profile), compose);
        match compose {
            ToolState::Found { .. } => {}
            ToolState::Missing => return Err(missing("Docker Compose", "docker-compose")),
            ToolState::Failed(error) => return Err(error),
        }
        Ok(Self {
            docker,
            socket: socket?,
            project: project.to_owned(),
            kind,
            lock,
            log: host
                .files
                .join("logs")
                .join(format!("compose-{profile}.{project}.log")),
            host: Arc::clone(host),
        })
    }

    /// Goes on when nobody listens any more, so that a project is not left half started.
    fn run(self, args: Vec<String>, folder: Option<PathBuf>) -> ComposeRun {
        let (send, progress) = mpsc::channel(256);
        let cancel = Cancel::default();
        let asked = cancel.clone();
        tokio::spawn(async move {
            let end = self.compose(args, folder, asked, &send).await;
            // Free before the end is told: the listener may start the next one at once.
            drop(self);
            drop(send.send(ComposeProgress::Ended(end)).await);
        });
        ComposeRun { progress, cancel }
    }

    async fn compose(
        &self,
        args: Vec<String>,
        folder: Option<PathBuf>,
        cancel: Cancel,
        send: &mpsc::Sender<ComposeProgress>,
    ) -> ComposeEnd {
        let mut env = self.host.tool_env();
        let address = format!("unix://{}", self.socket.display());
        env.push(("DOCKER_HOST", address.into()));
        let job = Job {
            program: &self.docker,
            args,
            env,
            lock: &self.lock,
            log: &self.log,
            folder,
            cancel: cancel.clone(),
        };
        let tell = |line: String| vec![ComposeProgress::Line(output::plain(&line))];
        let ran = job.run(send, tell).await;
        // Whoever follows has it all. The file was only there to outlive this program.
        drop(fs::remove_file(&self.log));
        let (ended, log) = match ran {
            Ok(ran) => ran,
            Err(error) => {
                let error = self.failed().cause(error.to_string());
                return ComposeEnd {
                    result: Err(error),
                    warnings: vec![],
                };
            }
        };
        let log = output::plain(&log);
        let result = if ended.success() {
            Ok(())
        } else if cancel.is_asked() {
            let what = format!("{} {} was cancelled", self.project, self.kind);
            Err(EngineError::new(ErrorCode::Cancelled, what)
                .fix("Check its containers: some of the work may be done"))
        } else {
            Err(self.reason(&log))
        };
        ComposeEnd {
            result,
            warnings: warnings(&log),
        }
    }

    fn failed(&self) -> EngineError {
        let not = match self.kind {
            "up" => "was not brought up",
            _ => "was not taken down",
        };
        EngineError::new(ErrorCode::ComposeFailed, format!("{} {not}", self.project))
            .fix("Read the output")
    }

    /// Names the container that is in the way, if there is one.
    fn reason(&self, log: &str) -> EngineError {
        let Some((name, why)) = log.lines().rev().find_map(container_error) else {
            let last = log.lines().rev().map(str::trim).find(|line| {
                let noise = output::warning(line).is_some();
                !line.is_empty() && !noise
            });
            let cause = last.map(|line| known_cause(without_prefix(line)).0);
            return match cause {
                Some(cause) => self.failed().cause(cause),
                None => self.failed(),
            };
        };
        let what = match self.kind {
            "up" => "did not start",
            _ => "was not removed",
        };
        let (cause, fix) = known_cause(why);
        let error = EngineError::new(ErrorCode::StartFailed, format!("{name} {what}"));
        let error = if cause.is_empty() {
            error
        } else {
            error.cause(cause)
        };
        error.fix(fix.unwrap_or("Read the output"))
    }
}

fn without_prefix(line: &str) -> &str {
    line.trim_start_matches("Error response from daemon: ")
}

/// ` Container shop-web-1 Error response from daemon: …`, or `dependency failed to start:
/// container shop-db-1 is unhealthy`.
fn container_error(line: &str) -> Option<(&str, &str)> {
    if let Some((_, rest)) = line.split_once("dependency failed to start: container ") {
        return rest.split_once(' ');
    }
    let (name, rest) = line.trim().strip_prefix("Container ")?.split_once(' ')?;
    let rest = rest.strip_prefix("Error")?;
    let why = rest.strip_prefix(" response from daemon: ").unwrap_or(rest);
    Some((name, why.trim()))
}

/// Compose reads variables from where it runs, and the app does not have those of a terminal. So
/// this one matters, unlike a note that a line of the file is old.
fn warnings(log: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for warning in log.lines().filter_map(output::warning) {
        if warning.contains("variable is not set") && !found.contains(&warning) {
            found.push(warning);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Compose, ContainerState, Mount, MountKind, query::tests::container};

    fn known(files: &[&str], folder: Option<&str>, env: &[&str]) -> KnownProject {
        let paths = |paths: &[&str]| paths.iter().map(PathBuf::from).collect();
        KnownProject {
            name: "shop".into(),
            compose: Compose {
                config_files: paths(files),
                working_dir: folder.map(Into::into),
                environment_files: paths(env),
            },
            missing: vec![],
        }
    }

    #[test]
    fn up_uses_the_projects_own_files() {
        let project = known(
            &["/my shop/a.yaml", "/other/b.yaml"],
            Some("/my shop"),
            &["/my shop/x.env"],
        );
        let expected = [
            "compose",
            "--progress",
            "plain",
            "-p",
            "shop",
            "--project-directory",
            "/my shop",
            "-f",
            "/my shop/a.yaml",
            "-f",
            "/other/b.yaml",
            "--env-file",
            "/my shop/x.env",
            "up",
            "-d",
        ];
        assert_eq!(up_args(&project), expected);
        let args = up_args(&known(&["/x/a.yaml"], None, &[]));
        assert_eq!(args[5..7], ["--project-directory", "/x"]);
    }

    /// The whole list, so that no flag about volumes, images or orphans can come in unseen.
    #[test]
    fn down_only_names_the_project() {
        let expected = ["compose", "--progress", "plain", "-p", "shop", "down"];
        assert_eq!(down_args("shop"), expected);
    }

    #[test]
    fn a_down_warns_about_unnamed_volumes_and_covers_only_its_project() {
        let mut db = container("shop-db", Some("shop"), ContainerState::Running);
        db.mounts.push(Mount {
            kind: MountKind::Volume,
            name: Some("v".into()),
            source: "/v".into(),
            destination: "/data".into(),
            writable: true,
        });
        let all = [
            db,
            container("shop-api", Some("shop"), ContainerState::Exited),
            container("x", Some("shop-wt-1"), ContainerState::Running),
        ];
        let plan = |profile: &str, project: &str, unnamed: &[&str]| {
            let unnamed = unnamed.iter().map(|name| (*name).to_owned()).collect();
            super::plan(profile, project, &all, &unnamed)
        };
        let first = plan("default", "shop", &["v"]).unwrap();
        let names: Vec<_> = first.items.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, ["shop-api-name", "shop-db-name"]);
        assert_eq!(first.warnings.len(), 1);
        assert!(first.warnings[0].starts_with("shop-db-name "));
        let same = plan("default", "shop", &["v"]).unwrap();
        assert_eq!(first.token, same.token);
        for (profile, project, unnamed) in [
            ("other", "shop", &["v"][..]),
            ("default", "shop-wt-1", &["v"]),
            ("default", "shop", &[]),
        ] {
            let other = plan(profile, project, unnamed).unwrap();
            assert_ne!(first.token, other.token, "{profile} {project}");
        }
        let error = plan("default", "none", &[]).unwrap_err();
        assert_eq!(error.code, ErrorCode::NoSuchProject);
    }

    #[test]
    fn finds_the_container_that_is_in_the_way() {
        let line = " Container shop-web-1 Error response from daemon: Bind for 0.0.0.0:80 failed";
        let expected = Some(("shop-web-1", "Bind for 0.0.0.0:80 failed"));
        assert_eq!(container_error(line), expected);
        let line = "dependency failed to start: container shop-db-1 is unhealthy";
        assert_eq!(container_error(line), Some(("shop-db-1", "is unhealthy")));
        assert_eq!(container_error(" Container shop-db-1 Started"), None);
        assert_eq!(container_error("Error response from daemon: no"), None);
    }

    #[test]
    fn keeps_the_warnings_that_matter_once() {
        let unset = r#"time="x" level=warning msg="The \"KEY\" variable is not set. Defaulting to a blank string.""#;
        let old = r#"time="x" level=warning msg="a.yaml: `version` is obsolete""#;
        let found = warnings(&[unset, old, unset].join("\n"));
        let expected = "The \"KEY\" variable is not set. Defaulting to a blank string.";
        assert_eq!(found, [expected]);
    }
}
