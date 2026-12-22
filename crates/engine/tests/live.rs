//! Reads the running Colima engine and changes nothing. Run with `just live`.

// The lints that allow `unwrap` in tests look for this attribute.
#[cfg(test)]
mod live {
    use std::{collections::BTreeSet, process::Command};

    use engine::{Config, Engine, HostEnv, Loop, ProfileState, ResourceKind};

    fn docker_ids(engine: &Engine) -> BTreeSet<String> {
        docker_lines(engine, &["ps", "--all", "--quiet", "--no-trunc"])
    }

    fn docker_lines(engine: &Engine, args: &[&str]) -> BTreeSet<String> {
        let docker = engine.host().docker.clone().expect("docker is installed");
        let output = Command::new(docker)
            .args(["--context", "colima"])
            .args(args)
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
    async fn lists_the_same_volumes_images_and_networks_as_docker() {
        let engine = Engine::discover().unwrap();
        let client = engine.connect("default").await.unwrap();
        for (kind, args) in [
            (ResourceKind::Volume, &["volume", "ls", "--quiet"][..]),
            (
                ResourceKind::Image,
                &["image", "ls", "--all", "--quiet", "--no-trunc"],
            ),
            (
                ResourceKind::Network,
                &[
                    "network",
                    "ls",
                    "--quiet",
                    "--no-trunc",
                    "--filter",
                    "type=custom",
                ],
            ),
        ] {
            let all = engine.resources(&client, kind).await.unwrap();
            let ids: BTreeSet<_> = all.iter().map(|one| one.id.clone()).collect();
            assert_eq!(ids, docker_lines(&engine, args), "{kind:?}");
            assert_eq!(ids.len(), all.len());
        }
        let sizes = engine.volume_sizes(&client).await.unwrap();
        assert!(sizes.values().any(|size| *size > 0));
    }

    #[tokio::test]
    #[ignore = "needs a running Colima"]
    async fn says_what_fills_the_disk() {
        let engine = Engine::discover().unwrap();
        let client = engine.connect("default").await.unwrap();
        let disk = engine.disk_use(&client).await.unwrap();
        assert_eq!(disk.rows.len(), 5, "the disk itself was read");
        assert!(disk.disk > 0 && disk.total() > 0);
        for row in &disk.rows {
            assert!(row.removable.is_none_or(|removable| removable <= row.size));
        }
    }

    #[tokio::test]
    #[ignore = "needs a running Colima"]
    async fn works_without_the_shells_environment() {
        let env = HostEnv {
            path: None,
            colima_home: None,
            ..HostEnv::from_process()
        };
        check(&Engine::new(&Config::load(&env).unwrap(), &env).unwrap()).await;
    }
}
