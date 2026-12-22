//! Runs the real program against a fake Docker and a fake Colima.

#[cfg(test)]
mod cli {
    use std::{
        process::{Output, Stdio},
        time::Duration,
    };

    use testkit::{FakeColima, FakeDocker, SECRET, Value, container, json};
    use tokio::process::Command;

    fn command(colima: &FakeColima, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_colimactl"));
        command
            .args(args)
            .env_clear()
            .env("HOME", colima.home())
            .env("PATH", colima.home())
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    async fn run(colima: &FakeColima, args: &[&str]) -> Output {
        let output = command(colima, args).output();
        tokio::time::timeout(Duration::from_secs(20), output)
            .await
            .unwrap()
            .unwrap()
    }

    /// Runs with `--json` and returns the exit code and the one object on stdout.
    async fn json(colima: &FakeColima, args: &[&str]) -> (i32, Value) {
        let output = run(colima, &[args, &["--json"]].concat()).await;
        let text = String::from_utf8(output.stdout).unwrap();
        assert_eq!(text.lines().count(), 1, "one object: {text}");
        let value: Value = text.parse().unwrap();
        assert_eq!(value["version"], 1);
        assert_ne!(
            value["data"].is_null(),
            value["error"].is_null(),
            "one of the two: {value}"
        );
        (output.status.code().unwrap(), value)
    }

    fn running() -> (FakeColima, FakeDocker) {
        let colima = FakeColima::new();
        let docker = FakeDocker::start(&colima.socket());
        colima.running("default");
        let mut web = container("web", "running");
        web["Labels"] = json!({
            "com.docker.compose.project": "shop", "com.docker.compose.service": "front",
        });
        web["Health"] = json!({ "Status": "unhealthy", "FailingStreak": 1 });
        docker.set(&[
            web,
            container("db", "running"),
            container("job", "restarting"),
        ]);
        (colima, docker)
    }

    #[tokio::test]
    async fn lists_containers() {
        let (colima, _docker) = running();
        let (code, all) = json(&colima, &["ps"]).await;
        assert_eq!((code, all["profile"].as_str()), (0, Some("default")));
        let names = |value: &Value| -> Vec<String> {
            let containers = value["data"]["containers"].as_array().unwrap();
            containers
                .iter()
                .map(|c| c["name"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(names(&all), ["db", "job", "web"]);
        assert_eq!(all["data"]["containers"][1]["looping"], "yes");
        assert_eq!(
            names(&json(&colima, &["ps", "--problems"]).await.1),
            ["job", "web"]
        );
        assert_eq!(
            names(&json(&colima, &["ps", "--project", "shop"]).await.1),
            ["web"]
        );

        let text = run(&colima, &["ps"]).await;
        let text = String::from_utf8(text.stdout).unwrap();
        assert!(text.contains("looping (exit 1)"), "{text}");
        assert!(!text.contains('\x1b'), "no color outside a terminal");
    }

    #[tokio::test]
    async fn sums_up_projects_and_profiles() {
        let (colima, _docker) = running();
        let projects = json(&colima, &["projects"]).await.1;
        let expected = json!([
            { "name": "shop", "parent": null, "ticket": null, "status": "unhealthy", "running": 1, "total": 1, "looping": 0, "unhealthy": 1 },
            { "name": null, "parent": null, "ticket": null, "status": "looping", "running": 1, "total": 2, "looping": 1, "unhealthy": 0 },
        ]);
        assert_eq!(projects["data"]["projects"], expected);
        let profiles = json(&colima, &["profiles"]).await.1;
        assert_eq!(profiles["profile"], Value::Null);
        assert_eq!(profiles["data"]["profiles"][0]["cpus"], 2);
    }

    #[tokio::test]
    async fn a_stopped_profile_is_an_answer_for_status_and_an_error_for_ps() {
        let colima = FakeColima::new();
        colima.stopped("default");
        let (code, status) = json(&colima, &["status"]).await;
        assert_eq!(
            (code, status["data"]["state"].as_str()),
            (0, Some("stopped"))
        );
        let (code, ps) = json(&colima, &["ps"]).await;
        assert_eq!(
            (code, ps["error"]["code"].as_str()),
            (3, Some("not_running"))
        );
        let (code, other) = json(&colima, &["ps", "--profile", "other"]).await;
        assert_eq!(
            (code, other["error"]["code"].as_str()),
            (3, Some("no_such_profile"))
        );
        assert_eq!(other["profile"], "other");

        let text = run(&colima, &["ps"]).await;
        assert!(text.stdout.is_empty());
        assert!(
            String::from_utf8(text.stderr)
                .unwrap()
                .contains("Fix: Run `colima start default`")
        );
    }

    #[tokio::test]
    async fn other_exit_codes() {
        let (colima, _docker) = running();
        let (code, error) = json(&colima, &["inspect", "nope"]).await;
        assert_eq!(
            (code, error["error"]["code"].as_str()),
            (1, Some("no_such_container"))
        );
        assert_eq!(run(&colima, &["nonsense"]).await.status.code(), Some(2));
        assert_eq!(
            run(&colima, &["logs", "web", "--tail", "0"])
                .await
                .status
                .code(),
            Some(2)
        );
        assert_eq!(run(&colima, &["--help"]).await.status.code(), Some(0));
    }

    #[tokio::test]
    async fn environment_values_are_never_shown() {
        let (colima, docker) = running();
        let mut shown = String::new();
        for args in [
            &["inspect", "shop/front"][..],
            &["ps"],
            &["status"],
            &["inspect", "nope"],
        ] {
            for args in [args.to_vec(), [args, &["--json"]].concat()] {
                let output = run(&colima, &args).await;
                shown += &String::from_utf8(output.stdout).unwrap();
                shown += &String::from_utf8(output.stderr).unwrap();
            }
        }
        assert!(docker.inspects() > 0 && shown.contains("PASSWORD"));
        assert!(!shown.contains(SECRET));
    }

    #[tokio::test]
    async fn logs() {
        let (colima, docker) = running();
        docker.set_logs(&[
            (1, "2026-01-01T10:00:00Z one\n"),
            (2, "2026-01-01T10:00:01Z \x1b[31mtwo\x1b[0m\n"),
            (1, "2026-01-01T10:00:02Z three\n"),
        ]);
        let logs = json(&colima, &["logs", "web", "--tail", "2"]).await.1;
        assert_eq!(logs["data"]["more"], true);
        let expected = json!([
            { "at": "2026-01-01T10:00:01Z", "stream": "stderr", "text": "two", "cut": false },
            { "at": "2026-01-01T10:00:02Z", "stream": "stdout", "text": "three", "cut": false },
        ]);
        assert_eq!(logs["data"]["lines"], expected);
        let text = run(&colima, &["logs", "web"]).await.stdout;
        assert_eq!(String::from_utf8(text).unwrap(), "one\ntwo\nthree\n");
    }

    #[tokio::test]
    async fn waits_for_a_change() {
        let (colima, docker) = running();
        let args = ["wait", "job", "--for", "exited", "--timeout", "10s"];
        let change = async {
            docker.wait_for_listener().await;
            docker.set(&[container("job", "exited")]);
            docker.event("job", "die");
        };
        let ((code, value), ()) = tokio::join!(json(&colima, &args), change);
        assert_eq!(
            (code, value["data"]["containers"][0]["state"].as_str()),
            (0, Some("exited"))
        );
    }

    #[tokio::test]
    async fn wait_ends_when_it_cannot_succeed() {
        let (colima, docker) = running();
        let (code, error) = json(&colima, &["wait", "db", "--for", "healthy"]).await;
        assert_eq!(
            (code, error["error"]["code"].as_str()),
            (1, Some("goal_impossible"))
        );

        let args = ["wait", "db", "--for", "exited", "--timeout", "1s"];
        let (code, error) = json(&colima, &args).await;
        assert_eq!(
            (code, error["error"]["code"].as_str()),
            (7, Some("timed_out"))
        );
        assert_eq!(error["error"]["cause"], "It is running");

        let args = ["wait", "db", "--for", "exited", "--timeout", "10s"];
        let remove = async {
            docker.wait_for_listener().await;
            docker.set(&[]);
            docker.event("db", "destroy");
        };
        let ((code, error), ()) = tokio::join!(json(&colima, &args), remove);
        assert_eq!(
            (code, error["error"]["code"].as_str()),
            (1, Some("goal_impossible"))
        );
    }

    #[tokio::test]
    async fn a_closed_pipe_is_not_a_failure() {
        let (colima, _docker) = running();
        let mut command = command(&colima, &["ps"]);
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        let output = child.wait_with_output().await.unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
    }
}
