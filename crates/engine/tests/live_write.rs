//! Acts on real containers that these tests make themselves, all labelled `colima-gui.test`.
//! Run with `just live-write`.

#[cfg(test)]
mod live_write {
    use std::process::Command;

    use engine::{Action, Client, Confirmed, Container, Engine, ErrorCode, Outcome, Target};
    use futures_util::StreamExt;

    /// Containers and volumes of one test. Only what is listed here is removed at the end.
    struct Made {
        docker: std::path::PathBuf,
        image: String,
        containers: Vec<String>,
        volumes: Vec<String>,
    }

    impl Made {
        fn new(engine: &Engine) -> Self {
            let docker = engine.host().docker.clone().expect("docker is installed");
            let mut made = Self {
                docker,
                image: String::new(),
                containers: vec![],
                volumes: vec![],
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

        fn volume_exists(&self, name: &str) -> bool {
            self.docker(&["volume", "inspect", name]).is_ok()
        }
    }

    impl Drop for Made {
        fn drop(&mut self) {
            for id in &self.containers {
                drop(self.docker(&["rm", "--force", id]));
            }
            for name in &self.volumes {
                drop(self.docker(&["volume", "rm", name]));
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
}
