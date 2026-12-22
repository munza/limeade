//! Reads the running Colima engine and changes nothing. Run with `just live`.

// The lints that allow `unwrap` in tests look for this attribute.
#[cfg(test)]
mod live {
    use std::{collections::BTreeSet, process::Command};

    use engine::{Config, Engine, HostEnv, Loop, ProfileState};

    fn docker_ids(engine: &Engine) -> BTreeSet<String> {
        let docker = engine.host().docker.as_ref().expect("docker is installed");
        let output = Command::new(docker)
            .args([
                "--context",
                "colima",
                "ps",
                "--all",
                "--quiet",
                "--no-trunc",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    async fn check(engine: &Engine) {
        let snapshot = engine.snapshot("default").await.unwrap();
        assert_eq!(snapshot.state, ProfileState::Connected);
        let ids: BTreeSet<_> = snapshot.containers.iter().map(|c| c.id.clone()).collect();
        assert_eq!(ids, docker_ids(engine));
        for container in snapshot.containers.iter().filter(|c| c.looping != Loop::No) {
            println!(
                "{}: loop {:?}, exit code {:?}",
                container.name, container.looping, container.exit_code
            );
        }
    }

    #[tokio::test]
    #[ignore = "needs a running Colima"]
    async fn lists_the_same_containers_as_docker() {
        check(&Engine::discover().unwrap()).await;
    }

    #[tokio::test]
    #[ignore = "needs a running Colima"]
    async fn works_without_the_shells_environment() {
        let home = HostEnv::from_process().home;
        let env = HostEnv {
            home,
            path: None,
            colima_home: None,
        };
        check(&Engine::new(&Config::load(&env).unwrap(), &env).unwrap()).await;
    }
}
