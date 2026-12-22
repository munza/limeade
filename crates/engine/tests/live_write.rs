//! Acts on real containers that these tests make themselves, all labelled `colima-gui.test`.
//! Run with `just live-write`.

#[cfg(test)]
mod live_write {
    use std::{path::Path, process::Command, time::Duration};

    use engine::{
        Action, Client, ComposeEnd, ComposeProgress, ComposeRun, Config, Confirmed, Container,
        DownConfirmed, Engine, ErrorCode, HostEnv, LogUpdate, Outcome, ResourceKind, Target,
        find_resource,
    };
    use futures_util::StreamExt;

    /// Containers and volumes of one test. Only what is listed here is removed at the end.
    struct Made {
        docker: std::path::PathBuf,
        image: String,
        containers: Vec<String>,
        volumes: Vec<String>,
        images: Vec<String>,
        networks: Vec<String>,
        projects: Vec<String>,
    }

    impl Made {
        fn new(engine: &Engine) -> Self {
            let docker = engine.host().docker.clone().expect("docker is installed");
            let mut made = Self {
                docker,
                image: String::new(),
                containers: vec![],
                volumes: vec![],
                images: vec![],
                networks: vec![],
                projects: vec![],
            };
            let images = made
                .docker(&["images", "--format", "{{.Repository}}:{{.Tag}}"])
                .unwrap();
            // Nothing is pulled: that would leave an image behind.
            made.image = images
                .lines()
                .find(|image| image.contains("alpine"))
                .expect("these tests need any local image with alpine in its name")
                .to_owned();
            made
        }

        fn docker(&self, args: &[&str]) -> Result<String, String> {
            let output = Command::new(&self.docker)
                .args(["--context", "colima"])
                .args(args)
                .output()
                .unwrap();
            if output.status.success() {
                Ok(String::from_utf8(output.stdout).unwrap().trim().to_owned())
            } else {
                Err(String::from_utf8_lossy(&output.stderr).into_owned())
            }
        }

        /// Creates, without starting, a container that runs a shell command.
        fn container(&mut self, name: &str, options: &[&str], script: &str) -> String {
            let name = format!("colima-gui-test-{name}-{}", std::process::id());
            let mut args = vec!["create", "--label", "colima-gui.test=1", "--name", &name];
            args.extend(["--pull", "never", "--entrypoint", "sh"]);
            args.extend(options);
            let image = self.image.clone();
            args.extend([image.as_str(), "-c", script]);
            let id = self.docker(&args).unwrap();
            self.containers.push(id.clone());
            // The image may declare volumes of its own.
            let format = "{{range .Mounts}}{{println .Name}}{{end}}";
            let volumes = self.docker(&["inspect", "--format", format, &id]).unwrap();
            self.volumes
                .extend(volumes.split_whitespace().map(str::to_owned));
            id
        }

        fn volume(&mut self, name: &str) -> String {
            let name = format!("colima-gui-test-{name}-{}", std::process::id());
            let label = "colima-gui.test=1";
            self.docker(&["volume", "create", "--label", label, &name])
                .unwrap();
            self.volumes.push(name.clone());
            name
        }

        fn network(&mut self, name: &str) -> String {
            let name = format!("colima-gui-test-{name}-{}", std::process::id());
            let label = "colima-gui.test=1";
            self.docker(&["network", "create", "--label", label, &name])
                .unwrap();
            self.networks.push(name.clone());
            name
        }

        /// An empty image with two names. Never another name for an image that is there: the two
        /// would be one item, and be removed together.
        fn image(&mut self) -> [String; 2] {
            let names =
                ["one", "two"].map(|tag| format!("colima-gui-test-{}:{tag}", std::process::id()));
            let mut import = Command::new(&self.docker)
                .args(["--context", "colima", "import"])
                .args(["--change", "LABEL colima-gui.test=1", "-", &names[0]])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            // The end of an archive with nothing in it.
            let empty = [0; 1024];
            std::io::Write::write_all(&mut import.stdin.take().unwrap(), &empty).unwrap();
            assert!(import.wait().unwrap().success());
            self.images.push(names[0].clone());
            self.docker(&["tag", &names[0], &names[1]]).unwrap();
            self.images.push(names[1].clone());
            names
        }

        /// Writes the file of a Compose project with a name of its own, and creates its containers
        /// and networks. Returns the name.
        fn project(&mut self, folder: &Path, name: &str, services: &str) -> String {
            let name = format!("colima-gui-test-{name}-{}", std::process::id());
            assert!(name.starts_with("colima-gui-test-"));
            let services = services.replace(
                "BASE",
                &format!(
                    "image: {}, pull_policy: never, stop_grace_period: 1s, labels: *l",
                    self.image
                ),
            );
            let text = format!(
                "x-l: &l {{ colima-gui.test: '1' }}\nservices:\n{services}\n\
                 volumes: {{ data: {{ labels: *l }} }}\n\
                 networks: {{ default: {{ labels: *l }} }}\n"
            );
            let file = folder.join("compose.yaml");
            std::fs::write(&file, text).unwrap();
            self.projects.push(name.clone());
            let file = file.to_str().unwrap();
            self.docker(&["compose", "-p", &name, "-f", file, "create"])
                .unwrap();
            self.note(&name);
            name
        }

        /// Notes what a project has now, so that it is removed at the end.
        fn note(&mut self, project: &str) {
            let label = format!("label=com.docker.compose.project={project}");
            let list = |args: &[&str]| -> Vec<String> {
                let args = [args, &["--filter", &label]].concat();
                let found = self.docker(&args).unwrap();
                found.split_whitespace().map(str::to_owned).collect()
            };
            let containers = list(&["ps", "-aq", "--no-trunc"]);
            let mut volumes = list(&["volume", "ls", "-q"]);
            let networks = list(&["network", "ls", "-q"]);
            for id in &containers {
                let format = "{{range .Mounts}}{{println .Name}}{{end}}";
                let mounts = self.docker(&["inspect", "--format", format, id]).unwrap();
                volumes.extend(mounts.split_whitespace().map(str::to_owned));
            }
            self.containers.extend(containers);
            self.volumes.extend(volumes);
            self.networks.extend(networks);
        }

        fn volume_exists(&self, name: &str) -> bool {
            self.docker(&["volume", "inspect", name]).is_ok()
        }
    }

    impl Drop for Made {
        fn drop(&mut self) {
            for project in &self.projects.clone() {
                self.note(project);
            }
            for id in &self.containers {
                drop(self.docker(&["rm", "--force", id]));
            }
            for name in &self.volumes {
                drop(self.docker(&["volume", "rm", name]));
            }
            for name in &self.images {
                drop(self.docker(&["image", "rm", name]));
            }
            for name in &self.networks {
                drop(self.docker(&["network", "rm", name]));
            }
        }
    }

    async fn act(client: &Client, action: Action, ids: &[&String]) -> Vec<Outcome> {
        let targets = ids
            .iter()
            .map(|id| Target {
                id: (*id).clone(),
                name: "test".into(),
            })
            .collect();
        client.act(action, targets).collect().await
    }

    async fn read(client: &Client, id: &str) -> Container {
        let containers = client.containers().await.unwrap();
        containers
            .into_iter()
            .find(|container| container.id == id)
            .unwrap()
    }

    async fn start() -> (Client, Made) {
        let engine = Engine::discover().unwrap();
        (engine.connect("default").await.unwrap(), Made::new(&engine))
    }

    const FOREVER: &str = "trap 'exit 0' TERM; while :; do sleep 0.1; done";

    #[tokio::test]
    #[ignore = "makes containers in Colima"]
    async fn starts_restarts_stops_and_removes() {
        let (client, mut made) = start().await;
        let volume = format!("colima-gui-test-{}", std::process::id());
        let mount = format!("{volume}:/named");
        let id = made.container("life", &["-v", &mount, "-v", "/unnamed"], FOREVER);
        assert!(
            made.volumes.contains(&volume) && made.volumes.len() >= 2,
            "{:?}",
            made.volumes
        );

        assert_eq!(act(&client, Action::Start, &[&id]).await[0].result, Ok(()));
        let started = read(&client, &id).await;
        assert!(started.is_up());
        assert_eq!(
            act(&client, Action::Restart, &[&id]).await[0].result,
            Ok(())
        );
        assert_ne!(read(&client, &id).await.started_at, started.started_at);

        let ids = [id.clone()];
        let refused = client.plan_removal(&ids).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::StillRunning);
        assert_eq!(act(&client, Action::Stop, &[&id]).await[0].result, Ok(()));
        assert!(!read(&client, &id).await.is_up());

        let plan = client.plan_removal(&ids).await.unwrap();
        assert_eq!(plan.warnings.len(), 1);
        let changed = client.remove(&ids, "another token").await.unwrap();
        assert_eq!(changed, Confirmed::Changed(plan.clone()));
        let Confirmed::Done(done) = client.remove(&ids, &plan.token).await.unwrap() else {
            panic!("the plan did not change");
        };
        assert_eq!(done[0].result, Ok(()));
        for volume in &made.volumes {
            assert!(
                made.volume_exists(volume),
                "{volume} was removed with its container"
            );
        }

        let gone = client.remove(&ids, &plan.token).await.unwrap_err();
        assert_eq!(gone.code, ErrorCode::NoSuchContainer);
        let gone = act(&client, Action::Start, &[&id])
            .await
            .remove(0)
            .result
            .unwrap_err();
        assert_eq!(gone.code, ErrorCode::NoSuchContainer);
    }

    /// Plans the removal of exactly one thing, and does it.
    async fn remove_one(
        engine: &Engine,
        client: &Client,
        kind: ResourceKind,
        name: &str,
    ) -> Vec<String> {
        assert!(name.starts_with("colima-gui-test-"));
        let all = engine.resources(client, kind).await.unwrap();
        let found = find_resource(&all, name).unwrap();
        let ids = [found.id.clone()];
        let tags = found.tags.clone();
        let own = |tag: &String| tag.starts_with("colima-gui-test-");
        assert!(tags.iter().all(own), "nobody else's name: {tags:?}");
        let plan = engine.plan_resource_removal(client, kind, &ids).await;
        let plan = plan.unwrap();
        assert_eq!(plan.items.len(), 1);
        let typed = plan.type_name.as_deref();
        let done = engine.remove_resources(client, kind, &ids, &plan.token, typed);
        let Confirmed::Done(done) = done.await.unwrap() else {
            panic!("the plan did not change");
        };
        assert_eq!(done[0].result, Ok(()));
        let left = engine.resources(client, kind).await.unwrap();
        assert!(find_resource(&left, name).is_err(), "{name} is gone");
        tags
    }

    #[tokio::test]
    #[ignore = "makes a volume, an image and a network in Colima"]
    async fn removes_an_unused_volume_image_and_network() {
        let engine = Engine::discover().unwrap();
        let (client, mut made) = start().await;
        let (volume, network) = (made.volume("unused"), made.network("unused"));
        let image = made.image();
        remove_one(&engine, &client, ResourceKind::Volume, &volume).await;
        remove_one(&engine, &client, ResourceKind::Network, &network).await;
        let tags = remove_one(&engine, &client, ResourceKind::Image, &image[1]).await;
        assert_eq!(tags.len(), 2, "both names went: {tags:?}");
    }

    #[tokio::test]
    #[ignore = "makes a volume and a container in Colima"]
    async fn a_volume_that_comes_into_use_stays() {
        let engine = Engine::discover().unwrap();
        let (client, mut made) = start().await;
        let volume = made.volume("late");
        let (kind, ids) = (ResourceKind::Volume, [volume.clone()]);
        let plan = engine.plan_resource_removal(&client, kind, &ids).await;
        let plan = plan.unwrap();
        // The dialog is open, and something starts to use it.
        made.container("late", &["-v", &format!("{volume}:/x")], FOREVER);
        let typed = plan.type_name.as_deref();
        let done = engine.remove_resources(&client, kind, &ids, &plan.token, typed);
        assert_eq!(done.await.unwrap_err().code, ErrorCode::InUse);
        assert!(made.volume_exists(&volume));
    }

    #[tokio::test]
    #[ignore = "makes containers in Colima"]
    async fn a_group_goes_on_when_one_fails() {
        let (client, mut made) = start().await;
        let first = made.container("port-a", &["-p", "127.0.0.1::9"], FOREVER);
        assert_eq!(
            act(&client, Action::Start, &[&first]).await[0].result,
            Ok(())
        );
        let port = read(&client, &first).await.ports[0].public.unwrap();

        let taken = format!("127.0.0.1:{port}:9");
        let blocked = made.container("port-b", &["-p", &taken], FOREVER);
        let broken = made.container("exits", &[], "exit 3");
        let job = made.container("job", &[], "exit 0");
        let outcomes = act(&client, Action::Start, &[&blocked, &broken, &job]).await;
        let error = |id: &String| {
            let outcome = outcomes
                .iter()
                .find(|outcome| outcome.target.id == *id)
                .unwrap();
            outcome.result.clone().err()
        };
        let blocked = error(&blocked).unwrap();
        assert_eq!(blocked.code, ErrorCode::StartFailed);
        assert_eq!(
            blocked.cause,
            Some(format!("Port {port} is already in use")),
            "{blocked:?}"
        );
        let broken = error(&broken).unwrap();
        assert_eq!(broken.code, ErrorCode::ExitedAtOnce);
        assert!(broken.message.ends_with("exit code 3"));
        assert_eq!(error(&job), None);
    }

    #[tokio::test]
    #[ignore = "makes containers in Colima"]
    async fn a_container_that_ignores_stop_can_be_killed() {
        let (client, mut made) = start().await;
        let id = made.container(
            "stubborn",
            &["--stop-timeout", "60"],
            "trap '' TERM; while :; do sleep 0.1; done",
        );
        assert_eq!(act(&client, Action::Start, &[&id]).await[0].result, Ok(()));
        assert_eq!(act(&client, Action::Kill, &[&id]).await[0].result, Ok(()));
        assert!(!read(&client, &id).await.is_up());
    }

    /// Writes our own files to a folder of the test, not to the user's.
    fn engine_in(home: &Path) -> Engine {
        let real = Engine::discover().unwrap().host();
        let env = HostEnv {
            home: home.to_path_buf(),
            colima_home: Some(real.colima_home.clone()),
            docker_config: Some(real.docker_config.clone()),
            ..HostEnv::from_process()
        };
        Engine::new(&Config::default(), &env).unwrap()
    }

    async fn end(mut run: ComposeRun) -> (Vec<String>, ComposeEnd) {
        let mut lines = vec![];
        loop {
            match next(&mut run.progress).await {
                ComposeProgress::Line(line) => lines.push(line),
                ComposeProgress::Ended(end) => return (lines, end),
            }
        }
    }

    #[tokio::test]
    #[ignore = "makes a Compose project in Colima"]
    async fn a_project_goes_down_and_up_with_its_data() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("a folder");
        std::fs::create_dir(&folder).unwrap();
        let engine = engine_in(home.path());
        let (client, mut made) = start().await;
        let services = "  web: { BASE, entrypoint: [sh, -c, 'hostname >> /data/x; sleep 600'], \
                        environment: { A: $NOT_SET_HERE }, volumes: ['data:/data', '/unnamed'] }\n  \
                        db: { BASE, entrypoint: [sleep, '600'] }";
        let project = made.project(&folder, "compose", services);
        let up = async || {
            let run = engine.compose_up(&client, &project).await.unwrap();
            let (lines, ended) = end(run).await;
            assert_eq!(ended.result, Ok(()), "{lines:?}");
            assert_eq!(ended.warnings.len(), 1, "{ended:?}");
            assert!(ended.warnings[0].contains("NOT_SET_HERE"));
        };
        let own = async || {
            let mut all = client.containers().await.unwrap();
            all.retain(|container| container.project.as_ref() == Some(&project));
            all
        };
        up().await;
        made.note(&project);
        let running = own().await;
        assert!(running.len() == 2 && running.iter().all(Container::is_up));
        let written = |id: &str| made.docker(&["exec", id, "cat", "/data/x"]).unwrap();
        let web = running.iter().find(|c| c.name.contains("web")).unwrap();
        let first = written(&web.id);

        let plan = engine.plan_compose_down(&client, &project).await.unwrap();
        assert_eq!(plan.items.len(), 2);
        assert!(plan.warnings.iter().any(|warning| warning.contains("web")));
        let other = engine.compose_down(&client, &project, "other").await;
        assert!(matches!(other.unwrap(), DownConfirmed::Changed(new) if new == plan));
        let down = engine.compose_down(&client, &project, &plan.token).await;
        let DownConfirmed::Started(run) = down.unwrap() else {
            panic!("the plan did not change");
        };
        let (lines, ended) = end(run).await;
        assert_eq!(ended.result, Ok(()), "{lines:?}");
        assert_eq!(own().await, []);
        let label = format!("label=com.docker.compose.project={project}");
        let networks = made.docker(&["network", "ls", "-q", "--filter", &label]);
        assert_eq!(networks.unwrap(), "");
        assert!(made.volume_exists(&format!("{project}_data")));

        up().await;
        made.note(&project);
        let again = own().await;
        let web = again.iter().find(|c| c.name.contains("web")).unwrap();
        let second = made.docker(&["exec", &web.id, "cat", "/data/x"]).unwrap();
        assert!(second.starts_with(&first) && second.len() > first.len());
    }

    #[tokio::test]
    #[ignore = "makes Compose projects in Colima"]
    async fn an_up_names_the_container_that_fails_and_can_be_cancelled() {
        let home = tempfile::tempdir().unwrap();
        let engine = engine_in(home.path());
        let (client, mut made) = start().await;
        let first = made.container("taken", &["-p", "127.0.0.1::9"], FOREVER);
        act(&client, Action::Start, &[&first]).await;
        let port = read(&client, &first).await.ports[0].public.unwrap();
        let services =
            format!("  web: {{ BASE, entrypoint: [sleep, '600'], ports: ['127.0.0.1:{port}:9'] }}");
        let project = made.project(home.path(), "port", &services);
        let run = engine.compose_up(&client, &project).await.unwrap();
        let error = end(run).await.1.result.unwrap_err();
        assert_eq!(error.message, format!("{project}-web-1 did not start"));
        let cause = format!("Port {port} is already in use");
        assert_eq!(error.cause, Some(cause));

        let services = "  db: { BASE, entrypoint: [sleep, '600'], healthcheck: { test: 'false', \
                        interval: 1s, retries: 1000 } }\n  \
                        web: { BASE, entrypoint: [sleep, '600'], depends_on: { db: { condition: \
                        service_healthy } } }";
        let project = made.project(home.path(), "waits", services);
        let mut run = engine.compose_up(&client, &project).await.unwrap();
        let busy = engine.compose_up(&client, &project).await.unwrap_err();
        assert_eq!(busy.code, ErrorCode::Busy);
        while !matches!(next(&mut run.progress).await, ComposeProgress::Line(line) if line.contains("Waiting"))
        {
        }
        let asked = std::time::Instant::now();
        run.cancel.cancel();
        let error = end(run).await.1.result.unwrap_err();
        assert_eq!(error.code, ErrorCode::Cancelled);
        assert!(
            asked.elapsed() < Duration::from_secs(5),
            "it stopped by itself"
        );
        let run = engine
            .compose_up(&client, &project)
            .await
            .expect("free again");
        run.cancel.cancel();
        end(run).await;
    }

    async fn next<T>(updates: &mut tokio::sync::mpsc::Receiver<T>) -> T {
        let next = tokio::time::timeout(Duration::from_secs(20), updates.recv());
        next.await
            .expect("an update in time")
            .expect("the stream goes on")
    }

    #[tokio::test]
    #[ignore = "makes containers in Colima"]
    async fn follows_a_log_through_restarts() {
        let (client, mut made) = start().await;
        let script = "echo out; echo err >&2; sleep 1; exit 3";
        for options in [
            &["--restart", "on-failure:1"][..],
            &["--restart", "on-failure:1", "-t"],
        ] {
            let id = made.container(&format!("log{}", options.len()), options, script);
            let mut updates = client.follow(&id, 10);
            made.docker(&["start", &id]).unwrap();
            let (mut lines, mut ends) = (vec![], vec![]);
            while ends.len() < 2 {
                match next(&mut updates).await.unwrap() {
                    LogUpdate::Lines(new) => lines.extend(new.into_iter().map(|line| line.text)),
                    LogUpdate::Ended(ended) => ends.push((ended.exit_code, ended.restarting)),
                }
            }
            lines.sort();
            assert_eq!(lines, ["err", "err", "out", "out"], "each line once");
            assert_eq!(ends[1], (Some(3), false));
            assert!(ends[0].1, "it restarted: {ends:?}");
        }
    }

    #[tokio::test]
    #[ignore = "makes containers in Colima"]
    async fn counts_cpu_and_memory_as_docker_does() {
        let (client, mut made) = start().await;
        // One full core, and enough memory to compare.
        let script = "x=$(head -c 30000000 /dev/zero | tr '\\0' x); while :; do :; done";
        let id = made.container("busy", &["--memory", "300m", "--cpus", "0.5"], script);
        made.docker(&["start", &id]).unwrap();
        tokio::time::sleep(Duration::from_secs(4)).await;
        let mut readings = client.stats(vec![id.clone()]);
        let format = "{{.CPUPerc}} {{.MemPerc}}";
        // At the same time, because each measures its own second.
        let docker = made.docker.clone();
        let args = [
            "--context",
            "colima",
            "stats",
            "--no-stream",
            "--format",
            format,
            &id,
        ]
        .map(str::to_owned);
        let theirs = tokio::task::spawn_blocking(move || {
            Command::new(docker).args(args).output().unwrap().stdout
        });
        let mut ours = vec![];
        for _ in 0..3 {
            ours.push(next(&mut readings).await.stats);
        }
        let theirs = String::from_utf8(theirs.await.unwrap()).unwrap();
        let percents: Vec<f64> = theirs
            .split_whitespace()
            .map(|text| text.trim_end_matches('%').parse().unwrap())
            .collect();
        let cpu = ours.iter().map(|stats| stats.cpu_percent).sum::<f64>() / 3.;
        assert!((cpu / percents[0] - 1.).abs() < 0.05, "{cpu} and {theirs}");
        let last = ours[2];
        assert_eq!(last.memory_limit, 300 << 20);
        let memory = f64::from(u32::try_from(last.memory).unwrap()) / f64::from(300 << 20) * 100.;
        assert!(
            (memory / percents[1] - 1.).abs() < 0.05,
            "{memory} and {theirs}"
        );
    }
}
