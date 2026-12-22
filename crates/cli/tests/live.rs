//! Reads the running Colima engine and changes nothing. Run with `just live`.

#[cfg(test)]
mod live {
    use std::{collections::BTreeSet, env, path::PathBuf, process::Command};

    use testkit::{FakeColima, Value};

    fn stdout(command: &mut Command) -> String {
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    #[test]
    #[ignore = "needs a running Colima"]
    fn lists_the_same_containers_as_docker() {
        let real = env::var_os("COLIMA_HOME").map_or_else(
            || PathBuf::from(env::var_os("HOME").unwrap()).join(".colima"),
            PathBuf::from,
        );
        // `ps` remembers projects in the home folder, and the user's own is not for tests.
        let own = FakeColima::new();
        let mut ps = Command::new(env!("CARGO_BIN_EXE_colimactl"));
        ps.args(["ps", "--json"]);
        ps.env("HOME", own.home()).env("COLIMA_HOME", real);
        let shown = stdout(&mut ps);
        let shown: Value = shown.parse().unwrap();
        let containers = shown["data"]["containers"].as_array().unwrap();
        let shown: BTreeSet<_> = containers
            .iter()
            .map(|c| c["id"].as_str().unwrap().to_owned())
            .collect();
        let args = [
            "--context",
            "colima",
            "ps",
            "--all",
            "--quiet",
            "--no-trunc",
        ];
        let docker = stdout(Command::new("docker").args(args));
        let docker: BTreeSet<_> = docker.lines().map(str::to_owned).collect();
        assert_eq!(shown, docker);
    }
}
