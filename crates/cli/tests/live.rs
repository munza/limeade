//! Reads the running Colima engine and changes nothing. Run with `just live`.

#[cfg(test)]
mod live {
    use std::{collections::BTreeSet, process::Command};

    use testkit::Value;

    fn stdout(program: &str, args: &[&str]) -> String {
        let output = Command::new(program).args(args).output().unwrap();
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
        let shown = stdout(env!("CARGO_BIN_EXE_colimactl"), &["ps", "--json"]);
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
        let docker: BTreeSet<_> = stdout("docker", &args).lines().map(str::to_owned).collect();
        assert_eq!(shown, docker);
    }
}
