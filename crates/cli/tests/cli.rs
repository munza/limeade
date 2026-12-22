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
        tokio::time::timeout(Duration::from_secs(40), output)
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
        assert!(
            !value["data"].is_null() || !value["error"].is_null(),
            "an answer: {value}"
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
    async fn follows_a_log_until_the_container_ends_for_good() {
        let (colima, docker) = running();
        docker.set_logs(&[(1, "2026-01-01T10:00:01Z one\n")]);
        let run = |state: &str, started: u32, finished: u32| {
            json!({
                "Status": state, "Running": state != "exited", "Restarting": state == "restarting",
                "ExitCode": 3, "StartedAt": format!("2026-01-01T10:00:{started:02}Z"),
                "FinishedAt": format!("2026-01-01T10:00:{finished:02}Z"),
            })
        };
        docker.set_run("web", run("running", 0, 0));
        let changes = async {
            docker.until(|docker| docker.log_streams() == 1).await;
            docker.set_run("web", run("restarting", 0, 4));
            docker.end_logs();
            docker.until(|docker| docker.log_streams() == 0).await;
            docker.set_run("web", run("running", 6, 4));
            docker.until(|docker| docker.log_streams() == 1).await;
            docker.log(2, "2026-01-01T10:00:07Z two\n");
            docker.set_run("web", run("exited", 6, 8));
            docker.end_logs();
        };
        let args = ["logs", "web", "--follow", "--json"];
        let (output, ()) = tokio::join!(self::run(&colima, &args), changes);
        let text = String::from_utf8(output.stdout).unwrap();
        let lines: Vec<Value> = text.lines().map(|line| line.parse().unwrap()).collect();
        let short: Vec<Value> = lines
            .iter()
            .map(|line| match &line["data"]["ended"] {
                Value::Null => line["data"]["text"].clone(),
                ended => json!([
                    ended["exit_code"],
                    ended["ran_seconds"],
                    ended["restarting"]
                ]),
            })
            .collect();
        assert_eq!(
            json!(short),
            json!(["one", [3, 4, true], "two", [3, 2, false]])
        );
        assert_eq!(output.status.code(), Some(0));
    }

    #[tokio::test]
    async fn reads_cpu_and_memory() {
        let (colima, _docker) = running();
        let (code, all) = json(&colima, &["stats"]).await;
        assert_eq!(code, 0);
        let expected = |name: &str| {
            json!({
                "id": name, "name": name, "cpu_percent": 50.0, "memory_bytes": 70,
                "memory_limit_bytes": 1000,
            })
        };
        assert_eq!(
            all["data"]["containers"],
            json!([expected("db"), expected("web")])
        );
        let (code, stopped) = json(&colima, &["stats", "job"]).await;
        assert_eq!(
            (code, stopped["error"]["code"].as_str()),
            (1, Some("container_stopped"))
        );
    }

    #[tokio::test]
    async fn waits_for_a_change() {
        let (colima, docker) = running();
        let args = ["wait", "job", "--for", "exited", "--timeout", "30s"];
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

    fn stopped() -> (FakeColima, FakeDocker) {
        let (colima, docker) = running();
        let in_shop = |id: &str, state: &str| {
            let mut one = container(id, state);
            one["Labels"] = json!({ "com.docker.compose.project": "shop" });
            one
        };
        docker.set(&[
            in_shop("a", "exited"),
            in_shop("b", "exited"),
            in_shop("c", "running"),
            container("other", "exited"),
        ]);
        (colima, docker)
    }

    #[tokio::test]
    async fn starts_only_the_stopped_containers_of_a_project() {
        let (colima, docker) = stopped();
        docker.fail(
            "b",
            500,
            "Bind for 0.0.0.0:80 failed: port is already allocated",
        );
        let (code, answer) = json(&colima, &["start", "--project", "shop"]).await;
        assert_eq!(
            (code, answer["error"]["code"].as_str()),
            (5, Some("some_failed"))
        );
        let results = &answer["data"]["results"];
        assert_eq!(
            (results[0]["name"].as_str(), results[0]["ok"].as_bool()),
            (Some("a"), Some(true))
        );
        assert_eq!(results[1]["error"]["code"], "start_failed");
        assert_eq!(results[1]["error"]["cause"], "Port 80 is already in use");
        let mut changes = docker.changes();
        changes.sort();
        assert_eq!(
            changes,
            ["POST containers/a start", "POST containers/b start"]
        );

        let (code, answer) = json(&colima, &["start", "--project", "nothing"]).await;
        assert_eq!(
            (code, answer["error"]["code"].as_str()),
            (1, Some("no_such_project"))
        );
    }

    #[tokio::test]
    async fn stops_a_container_and_says_why_one_failed() {
        let (colima, docker) = stopped();
        assert_eq!(json(&colima, &["stop", "c"]).await.0, 0);
        assert_eq!(docker.changes(), ["POST containers/c stop"]);
        docker.fail("a", 500, "strange");
        let (code, answer) = json(&colima, &["restart", "a"]).await;
        assert_eq!(
            (code, answer["error"]["cause"].as_str()),
            (1, Some("strange"))
        );
        assert_eq!(run(&colima, &["stop"]).await.status.code(), Some(2));
    }

    #[tokio::test]
    async fn removing_takes_two_steps() {
        let (colima, docker) = stopped();
        let (code, plan) = json(&colima, &["rm", "--project", "shop"]).await;
        assert_eq!(
            (code, plan["error"]["code"].as_str()),
            (4, Some("needs_confirmation"))
        );
        assert_eq!(
            plan["data"]["items"].as_array().unwrap().len(),
            2,
            "not the running one"
        );
        let token = plan["data"]["confirm"].as_str().unwrap();
        assert!(docker.changes().is_empty());

        // Without --json and without a terminal it does not wait for an answer either.
        let text = run(&colima, &["rm", "a"]).await;
        assert_eq!(text.status.code(), Some(4));
        assert!(docker.changes().is_empty());

        let (code, other) = json(&colima, &["rm", "a", "--confirm", token]).await;
        assert_eq!(
            (code, other["error"]["code"].as_str()),
            (4, Some("plan_changed"))
        );
        assert!(docker.changes().is_empty());

        let again = ["rm", "--project", "shop", "--confirm", token];
        assert_eq!(json(&colima, &again).await.0, 0);
        let mut changes = docker.changes();
        changes.sort();
        assert_eq!(
            changes,
            [
                "DELETE containers/a v=false&force=false&link=false",
                "DELETE containers/b v=false&force=false&link=false",
            ]
        );
        let (code, _) = json(&colima, &["rm", "c"]).await;
        assert_eq!(code, 1, "it runs");
    }

    #[tokio::test]
    async fn an_unnamed_volume_is_a_warning_and_changes_the_token() {
        let (colima, docker) = stopped();
        let mut a = container("a", "exited");
        a["Mounts"] = json!([{
            "Type": "volume", "Name": "abc", "Source": "/v", "Destination": "/data", "RW": true,
        }]);
        docker.set(&[a]);
        let plain = json(&colima, &["rm", "a"]).await.1;
        assert_eq!(plain["data"]["warnings"], json!([]));
        docker.set_unnamed_volumes(&["abc"]);
        let warned = json(&colima, &["rm", "a"]).await.1;
        assert!(
            warned["data"]["warnings"][0]
                .as_str()
                .unwrap()
                .contains("unnamed volume")
        );
        assert_ne!(plain["data"]["confirm"], warned["data"]["confirm"]);
    }
}
