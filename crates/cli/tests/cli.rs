//! Runs the real program against a fake Docker and a fake Colima.

#[cfg(test)]
mod cli {
    use std::{
        process::{Output, Stdio},
        time::Duration,
    };

    use testkit::{FakeColima, FakeDocker, SECRET, Value, container, image, json, network, volume};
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
            { "name": "shop", "parent": null, "ticket": null, "status": "unhealthy", "running": 1, "total": 1, "looping": 0, "unhealthy": 1, "missing_files": [] },
            { "name": null, "parent": null, "ticket": null, "status": "looping", "running": 1, "total": 2, "looping": 1, "unhealthy": 0, "missing_files": [] },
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
        // The one of that command may still be closing.
        docker.wait_for_no_listener().await;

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

    /// The project `shop` with one container, and a file for it.
    fn composed() -> (FakeColima, FakeDocker) {
        let (colima, docker) = running();
        colima.file("a shop/compose.yaml", "");
        let folder = colima.home().join("a shop");
        let mut web = container("web", "running");
        web["Labels"] = json!({
            "com.docker.compose.project": "shop",
            "com.docker.compose.project.working_dir": folder,
            "com.docker.compose.project.config_files": folder.join("compose.yaml"),
        });
        docker.set(&[web]);
        colima.compose("echo ' Container web Started' >&2");
        (colima, docker)
    }

    #[tokio::test]
    async fn takes_a_project_down_only_with_its_token_and_brings_it_up_again() {
        let (colima, docker) = composed();
        let (exit, plan) = json(&colima, &["down", "shop"]).await;
        assert_eq!((exit, code(&plan)), (4, "needs_confirmation"));
        assert_eq!(plan["data"]["items"][0]["name"], "web");
        let old = json(&colima, &["down", "shop", "--confirm", "old"]).await;
        assert_eq!((old.0, code(&old.1)), (4, "plan_changed"));
        assert!(colima.composed().is_empty());

        // What the user's terminal says about Docker and Compose must not matter.
        let token = plan["data"]["confirm"].as_str().unwrap();
        let mut down = command(&colima, &["down", "shop", "--confirm", token]);
        down.env("DOCKER_HOST", "tcp://elsewhere")
            .env("DOCKER_CONTEXT", "elsewhere")
            .env("COMPOSE_FILE", "other.yaml");
        let down = down.output().await.unwrap();
        assert_eq!(String::from_utf8(down.stdout).unwrap(), "shop down\n");
        let output = String::from_utf8(down.stderr).unwrap();
        assert_eq!(output, " Container web Started\n");

        docker.set(&[]);
        let projects = json(&colima, &["projects"]).await.1;
        let shop = &projects["data"]["projects"][0];
        assert_eq!((&shop["name"], &shop["total"]), (&json!("shop"), &json!(0)));
        let (exit, up) = json(&colima, &["up", "shop"]).await;
        assert_eq!((exit, &up["data"]["done"]), (0, &json!("up")), "{up}");
        let folder = colima.home().join("a shop").display().to_string();
        let real = std::fs::canonicalize(&folder).unwrap();
        let socket = colima.socket().display().to_string();
        let start = format!("|unix://{socket}|||compose --progress plain -p shop");
        let calls = colima.composed();
        assert_eq!(calls[0], format!("/{start} down"));
        let up = format!("{start} --project-directory {folder} -f {folder}/compose.yaml up -d");
        assert!(
            calls[1] == format!("{folder}{up}") || calls[1] == format!("{}{up}", real.display()),
            "{calls:?}"
        );
    }

    #[tokio::test]
    async fn an_up_says_what_went_wrong() {
        let (colima, docker) = composed();
        colima.compose(
            r#"cat >&2 <<'END'
time="x" level=warning msg="The \"KEY\" variable is not set. Defaulting to a blank string."
 Container web Error response from daemon: Bind for 0.0.0.0:80 failed: port is already allocated
END
exit 1"#,
        );
        let (exit, failed) = json(&colima, &["up", "shop"]).await;
        assert_eq!((exit, code(&failed)), (1, "start_failed"));
        assert_eq!(failed["error"]["message"], "web did not start");
        assert_eq!(failed["error"]["cause"], "Port 80 is already in use");
        let warning = failed["data"]["warnings"][0].as_str().unwrap();
        assert!(warning.starts_with("The \"KEY\" variable"), "{warning}");

        colima.compose("echo 'yaml: line 3: no' >&2; exit 15");
        let failed = json(&colima, &["up", "shop"]).await.1;
        assert_eq!(code(&failed), "compose_failed");
        assert_eq!(failed["error"]["cause"], "yaml: line 3: no");
        assert_eq!(
            code(&json(&colima, &["up", "none"]).await.1),
            "no_such_project"
        );

        std::fs::remove_file(colima.home().join("a shop/compose.yaml")).unwrap();
        let failed = json(&colima, &["up", "shop"]).await.1;
        assert_eq!(code(&failed), "file_missing");
        docker.set(&[]);
        docker.set_resources("volumes", &[volume("shop_data", Some("shop"))]);
        let left = json(&colima, &["projects"]).await.1;
        let missing = &left["data"]["projects"][0]["missing_files"];
        assert!(missing[0].as_str().unwrap().ends_with("compose.yaml"));
        docker.set_resources("volumes", &[]);
        let left = json(&colima, &["projects"]).await.1;
        assert_eq!(left["data"]["projects"], json!([]), "nothing is left of it");
    }

    #[tokio::test]
    async fn forgets_only_a_project_without_containers() {
        let (colima, docker) = composed();
        assert_eq!(json(&colima, &["ps"]).await.0, 0);
        let refused = json(&colima, &["forget", "shop"]).await.1;
        assert_eq!(code(&refused), "in_use");
        docker.set(&[]);
        assert_eq!(json(&colima, &["forget", "shop"]).await.0, 0);
        let again = json(&colima, &["forget", "shop"]).await.1;
        assert_eq!(code(&again), "no_such_project");
        assert!(colima.composed().is_empty());
    }

    #[tokio::test]
    async fn one_program_at_a_time_works_on_a_project() {
        let (colima, _docker) = composed();
        colima.compose("sleep 1");
        let args = ["up", "shop"];
        let (one, two) = tokio::join!(json(&colima, &args), json(&colima, &args));
        assert_eq!(colima.composed().len(), 1);
        let mut codes = [one.0, two.0];
        codes.sort_unstable();
        assert_eq!(codes, [0, 6], "{one:?} {two:?}");
    }

    #[tokio::test]
    async fn control_c_stops_compose() {
        let (colima, _docker) = composed();
        // `sleep` would take the signal and leave the shell to go on.
        colima.compose("trap 'echo stopped >&2; exit 130' INT; while :; do sleep 0.1; done");
        let up = command(&colima, &["up", "shop", "--json"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let started = async {
            while colima.composed().is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let limit = Duration::from_secs(20);
        tokio::time::timeout(limit, started).await.unwrap();
        let id = up.id().unwrap().to_string();
        let sent = Command::new("/bin/kill").args(["-INT", &id]).status();
        assert!(sent.await.unwrap().success());
        let output = tokio::time::timeout(limit, up.wait_with_output());
        let output = output.await.unwrap().unwrap();
        let text = String::from_utf8(output.stderr).unwrap();
        assert_eq!(text, "Stopping\nstopped\n");
        let answer: Value = String::from_utf8(output.stdout).unwrap().parse().unwrap();
        assert_eq!(code(&answer), "cancelled");
    }

    /// `work` runs with 3 containers, and `other` is stopped.
    fn two_profiles() -> (FakeColima, FakeDocker) {
        let (colima, docker) = running();
        colima.profiles(&[("work", "Running"), ("other", "Stopped")]);
        (colima, docker)
    }

    fn code(value: &Value) -> &str {
        value["error"]["code"].as_str().unwrap_or("none")
    }

    fn calls(colima: &FakeColima) -> Vec<String> {
        colima.calls()
    }

    #[tokio::test]
    async fn starts_a_profile_with_sizes_that_waited() {
        let (colima, _docker) = two_profiles();
        let on = ["--profile", "other", "profile"];
        let with = |args: &[&'static str]| [&on, args].concat();
        assert_eq!(
            json(&colima, &with(&["set", "--cpus", "4", "--disk", "70"]))
                .await
                .0,
            0
        );
        assert_eq!(
            code(&json(&colima, &with(&["set", "--disk", "50"])).await.1),
            "invalid_size"
        );
        let output = run(&colima, &with(&["start", "--memory", "8"])).await;
        assert!(output.status.success(), "{output:?}");
        assert_eq!(String::from_utf8(output.stdout).unwrap(), "other started\n");
        let steps = String::from_utf8(output.stderr).unwrap();
        assert_eq!(
            steps.lines().collect::<Vec<_>>(),
            [
                "Checking the settings",
                "Starting the virtual machine",
                "Starting Docker",
                "Connecting",
            ],
        );
        let expected = ["start --profile other --cpus 4 --memory 8 --disk 70"];
        assert_eq!(calls(&colima), expected);

        // It runs now, so there is nothing to do, and the sizes no longer wait.
        assert_eq!(json(&colima, &with(&["start"])).await.0, 0);
        assert_eq!(calls(&colima), expected);
        let (_, refused) = json(&colima, &with(&["start", "--cpus", "2"])).await;
        assert_eq!(code(&refused), "still_running");
    }

    #[tokio::test]
    async fn two_starts_at_once_run_colima_once() {
        let (colima, _docker) = two_profiles();
        colima.on("start", "sleep 1; sed 's/Stopped/Running/' \"$dir/list\" > \"$dir/new-list\"; mv \"$dir/new-list\" \"$dir/list\"");
        let args = ["--profile", "other", "profile", "start"];
        let (one, two) = tokio::join!(json(&colima, &args), json(&colima, &args));
        assert_eq!(calls(&colima).len(), 1);
        let mut codes = [one.0, two.0];
        codes.sort_unstable();
        assert_eq!(codes, [0, 6], "{one:?} {two:?}");
    }

    #[tokio::test]
    async fn a_start_goes_on_when_the_program_ends() {
        let (colima, _docker) = two_profiles();
        colima.on(
            "start",
            "for n in 1 2 3 4 5; do echo line; sleep 0.2; done; echo end > \"$dir/ended\"",
        );
        let args = ["--profile", "other", "profile", "start"];
        let mut first = command(&colima, &args).spawn().unwrap();
        let wait = async {
            while calls(&colima).is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .unwrap();
        first.kill().await.unwrap();
        let (exit, busy) = json(&colima, &args).await;
        assert_eq!((exit, code(&busy)), (6, "busy"), "{busy}");
        let wait = async {
            while !colima.home().join("ended").exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_locked_disk_needs_a_force_stop() {
        let (colima, _docker) = two_profiles();
        colima.on(
            "start",
            r#"if [ ! -f "$dir/unlocked" ]; then
              echo 'level=fatal msg="failed to run attach disk \"colima\", in use by instance `colima`"'
              exit 1
            fi
            sed 's/Stopped/Running/' "$dir/list" > "$dir/list.new"; mv "$dir/list.new" "$dir/list""#,
        );
        colima.on(
            "stop",
            r#"case "$*" in *--force*) touch "$dir/unlocked" ;; esac"#,
        );
        let start = ["--profile", "other", "profile", "start"];
        let (exit, locked) = json(&colima, &start).await;
        assert_eq!((exit, code(&locked)), (3, "disk_locked"));
        assert!(
            locked["error"]["fix"]
                .as_str()
                .unwrap()
                .contains("--force-stop")
        );
        assert_eq!(calls(&colima).len(), 1, "nothing is forced on its own");
        let (exit, _) = json(&colima, &[&start[..], &["--force-stop"]].concat()).await;
        assert_eq!(exit, 0);
        assert_eq!(
            calls(&colima)[1..],
            ["stop --force --profile other", "start --profile other"]
        );
        // On a profile that runs, it stops nothing.
        let (exit, _) = json(
            &colima,
            &["--profile", "work", "profile", "start", "--force-stop"],
        )
        .await;
        assert_eq!((exit, calls(&colima).len()), (0, 3));
    }

    #[tokio::test]
    async fn an_unknown_failure_gives_colimas_last_error() {
        let (colima, _docker) = two_profiles();
        colima.on(
            "start",
            "echo 'level=info msg=new'; echo 'level=fatal msg=\"it broke\"' >&2; exit 1",
        );
        let (exit, failed) = json(&colima, &["--profile", "other", "profile", "start"]).await;
        assert_eq!((exit, code(&failed)), (3, "colima_failed"));
        assert_eq!(failed["error"]["cause"], "it broke");
    }

    #[tokio::test]
    async fn stopping_a_profile_takes_two_steps() {
        let (colima, docker) = two_profiles();
        let stop = ["--profile", "work", "profile", "stop"];
        let (exit, plan) = json(&colima, &stop).await;
        assert_eq!((exit, code(&plan)), (4, "needs_confirmation"));
        assert_eq!(plan["data"]["stops"].as_array().unwrap().len(), 3);
        let token = plan["data"]["confirm"].as_str().unwrap().to_owned();
        let confirm = |token: String| {
            let args = [&stop[..], &["--confirm", &token]].concat();
            let args: Vec<String> = args.into_iter().map(str::to_owned).collect();
            args
        };
        docker.set(&[container("new", "running")]);
        let args = confirm(token);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (exit, changed) = json(&colima, &args).await;
        assert_eq!((exit, code(&changed)), (4, "plan_changed"));
        assert!(calls(&colima).is_empty());
        let args = confirm(changed["data"]["confirm"].as_str().unwrap().to_owned());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        assert_eq!(json(&colima, &args).await.0, 0);
        assert_eq!(calls(&colima), ["stop --profile work"]);
        assert_eq!(code(&json(&colima, &stop).await.1), "not_running");
    }

    #[tokio::test]
    async fn restarts_with_new_sizes() {
        let (colima, _docker) = two_profiles();
        let restart = ["--profile", "work", "profile", "restart", "--cpus", "6"];
        let plan = json(&colima, &restart).await.1;
        let token = plan["data"]["confirm"].as_str().unwrap();
        let (exit, done) = json(&colima, &[&restart[..], &["--confirm", token]].concat()).await;
        assert_eq!(exit, 0, "{done}");
        assert_eq!(
            calls(&colima),
            ["stop --profile work", "start --profile work --cpus 6"]
        );
    }

    #[tokio::test]
    async fn creates_a_profile_without_changing_the_context() {
        let (colima, _docker) = two_profiles();
        assert_eq!(
            code(&json(&colima, &["profile", "create", "other"]).await.1),
            "profile_exists"
        );
        assert_eq!(
            code(&json(&colima, &["profile", "create", "A"]).await.1),
            "invalid_name"
        );
        let (exit, made) = json(&colima, &["profile", "create", "new", "--cpus", "3"]).await;
        assert_eq!((exit, made["profile"].as_str()), (0, Some("new")), "{made}");
        let expected =
            "start --profile new --cpus 3 --memory 4 --disk 60 --arch aarch64 --activate=false";
        assert_eq!(calls(&colima), [expected]);
    }

    #[tokio::test]
    async fn data_is_never_deleted_without_a_person() {
        let (colima, _docker) = two_profiles();
        let delete = ["--profile", "other", "profile", "delete"];
        // Not on its own disk: keeping is not offered, and no token is given.
        for args in [&delete[..], &[&delete[..], &["--delete-data"]].concat()] {
            let (exit, refused) = json(&colima, args).await;
            assert_eq!((exit, code(&refused)), (4, "name_needed"));
            assert_eq!(refused["data"]["confirm"], Value::Null);
        }
        colima.file("_store/colima-other.json", r#"{"disk_formatted":true}"#);
        colima.file(
            ".config/colima/_store/colima-other.json",
            r#"{"disk_formatted":true}"#,
        );
        let (exit, plan) = json(&colima, &delete).await;
        assert_eq!((exit, code(&plan)), (4, "needs_confirmation"), "{plan}");
        let token = plan["data"]["confirm"].as_str().unwrap();
        let (exit, _) = json(&colima, &[&delete[..], &["--confirm", token]].concat()).await;
        assert_eq!(exit, 0);
        assert_eq!(calls(&colima), ["delete --profile other --force"]);
        let last = json(&colima, &["--profile", "work", "profile", "delete"])
            .await
            .1;
        assert_eq!(code(&last), "last_profile");
    }

    /// Only reads. `tools install` is tested in the engine, where it cannot reach the Homebrew of
    /// the Mac that runs this.
    /// A project with an image, a network and 4 volumes. Only its database runs.
    fn resources() -> (FakeColima, FakeDocker) {
        let colima = FakeColima::new();
        let docker = FakeDocker::start(&colima.socket());
        colima.running("default");
        let config = colima.home().join(".config/colima-gui");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("config.toml"), "rebuildable = [\"-venv$\"]").unwrap();
        let mut db = container("db", "running");
        db["ImageID"] = json!("sha256:pg");
        db["Labels"] = json!({ "com.docker.compose.project": "shop" });
        db["Mounts"] = json!([{
            "Type": "volume", "Name": "main", "Source": "/v", "Destination": "/data", "RW": true,
        }]);
        docker.set(&[db]);
        docker.set_resources(
            "volumes",
            &[
                volume("main", None),
                volume("app-venv", Some("shop")),
                volume("old_postgres", Some("shop")),
                volume("cache", None),
            ],
        );
        docker.set_resources(
            "images",
            &[
                image("sha256:pg", &["postgres:17"], None),
                image("sha256:app", &["app:1", "team/app:2"], Some("shop")),
                image(
                    &format!("sha256:{}", "0123456789abcdef".repeat(4)),
                    &[],
                    None,
                ),
            ],
        );
        let own = ["bridge", "host", "none"].map(|name| network(name, name, None));
        let mut networks = own.to_vec();
        networks.push(network("n1", "shop_default", Some("shop")));
        docker.set_resources("networks", &networks);
        (colima, docker)
    }

    #[tokio::test]
    async fn lists_volumes_images_and_networks() {
        let (colima, _docker) = resources();
        let list = async |args: &[&str]| {
            let (code, value) = json(&colima, args).await;
            assert_eq!(code, 0, "{value}");
            value["data"]["items"].as_array().unwrap().clone()
        };
        let brief = |items: &[Value]| -> Vec<String> {
            let line = |item: &Value| {
                let text = |key: &str| item[key].as_str().unwrap_or("-").to_owned();
                format!("{} {} {}", text("name"), text("project"), text("status"))
            };
            items.iter().map(line).collect()
        };
        let volumes = list(&["volumes"]).await;
        assert_eq!(
            brief(&volumes),
            [
                "app-venv shop rebuildable",
                "cache - unknown",
                "main shop in_use",
                "old_postgres shop likely_data"
            ]
        );
        assert_eq!(volumes[2]["used_by"], json!(["db"]));
        assert_eq!(volumes[2]["likely_data"], true);
        assert_eq!(volumes[0]["size_bytes"], Value::Null);
        assert_eq!(list(&["volumes", "--sizes"]).await[0]["size_bytes"], 5000);
        let removable = list(&["volumes", "--removable"]).await;
        assert_eq!(brief(&removable), ["app-venv shop rebuildable"]);
        assert_eq!(
            brief(&list(&["images"]).await),
            [
                "<none> 0123456789ab - unused",
                "app:1 shop unused",
                "postgres:17 shop in_use"
            ]
        );
        let networks = list(&["networks", "--project", "shop"]).await;
        assert_eq!(brief(&networks), ["shop_default shop unused"]);
        let text = run(&colima, &["images"]).await;
        let text = String::from_utf8(text.stdout).unwrap();
        assert!(text.contains("7000 B") || text.contains("6 KB"), "{text}");
    }

    #[tokio::test]
    async fn removes_an_image_with_all_its_names_in_two_steps() {
        let (colima, docker) = resources();
        let (code, plan) = json(&colima, &["images", "rm", "app:1", "0123"]).await;
        assert_eq!(code, 4);
        assert!(
            plan["data"]["warnings"][0]
                .as_str()
                .unwrap()
                .contains("team/app:2")
        );
        assert!(docker.changes().is_empty());
        let token = plan["data"]["confirm"].as_str().unwrap();
        let args = ["images", "rm", "0123", "team/app:2", "--confirm", token];
        let (code, done) = json(&colima, &args).await;
        assert_eq!(code, 0, "{done}");
        let changes = docker.changes();
        assert_eq!(changes.len(), 3, "{changes:?}");
        assert!(changes.iter().all(|change| change.contains("noprune=true")));
        assert!(changes.iter().all(|change| !change.contains("force=true")));
        assert_eq!(
            json(&colima, &["images", "rm", "postgres:17"]).await.1["error"]["code"],
            "in_use"
        );
        assert_eq!(
            json(&colima, &["images", "rm", "x"]).await.1["error"]["code"],
            "no_such_resource"
        );
    }

    #[tokio::test]
    async fn shows_what_fills_the_disk() {
        let (colima, docker) = resources();
        colima.filled(1_000_000);
        let (code, answer) = json(&colima, &["disk"]).await;
        assert_eq!(code, 0, "{answer}");
        let data = &answer["data"];
        let parts = data["parts"].as_array().unwrap();
        let kinds: Vec<_> = parts.iter().map(|p| p["kind"].as_str().unwrap()).collect();
        assert_eq!(
            kinds,
            ["images", "volumes", "build_cache", "containers", "other"]
        );
        let sum: u64 = parts
            .iter()
            .map(|p| p["size_bytes"].as_u64().unwrap())
            .sum();
        assert_eq!((data["used_bytes"].as_u64(), sum), (Some(sum), 1_000_000));
        assert_eq!(parts[2]["size_bytes"], 300, "without what images share");
        // The same volumes that `--removable` lists.
        let (_, listed) = json(&colima, &["volumes", "--removable"]).await;
        let count = listed["data"]["items"].as_array().unwrap().len();
        assert!(count > 0);
        assert_eq!(parts[1]["removable_bytes"], count * 5000);
        let text = run(&colima, &["disk"]).await.stdout;
        assert!(String::from_utf8(text).unwrap().contains("of 60.0 GB"));
        assert!(docker.changes().is_empty());
    }

    #[tokio::test]
    async fn a_disk_that_cannot_be_read_leaves_out_the_rest() {
        let (colima, _docker) = resources();
        let (code, answer) = json(&colima, &["disk"]).await;
        assert_eq!(code, 0, "{answer}");
        let parts = answer["data"]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 4);
    }

    #[tokio::test]
    async fn volumes_with_data_need_a_person() {
        let (colima, docker) = resources();
        for name in ["old_postgres", "cache"] {
            let (code, plan) = json(&colima, &["volumes", "rm", name]).await;
            assert_eq!(
                (code, plan["error"]["code"].as_str()),
                (4, Some("name_needed"))
            );
            assert_eq!(plan["data"]["confirm"], Value::Null, "no token for data");
            let fix = plan["error"]["fix"].as_str().unwrap();
            assert!(fix.ends_with(&format!("volumes rm {name}")), "{fix}");
        }
        let both = json(&colima, &["volumes", "rm", "cache", "app-venv"]).await;
        assert_eq!(both.1["error"]["code"], "name_needed");
        assert!(docker.changes().is_empty());

        let plan = json(&colima, &["volumes", "rm", "app-venv"]).await.1;
        let token = plan["data"]["confirm"].as_str().unwrap();
        let args = ["volumes", "rm", "app-venv", "--confirm", token];
        assert_eq!(json(&colima, &args).await.0, 0);
        assert_eq!(docker.changes().len(), 1);
    }

    #[tokio::test]
    async fn lists_the_tools() {
        let (colima, _docker) = running();
        let (exit, list) = json(&colima, &["tools"]).await;
        assert_eq!(exit, 0, "{list}");
        let tools = list["data"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 4);
        assert_eq!(tools[0]["name"], "colima");
        assert_eq!(tools[0]["version"], "0.10.3");
    }
}
