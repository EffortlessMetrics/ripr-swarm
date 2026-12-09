#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn rejects_unknown_subcommands_and_missing_root() {
    assert_eq!(
        run(&args(&["unknown"])),
        Err("unknown swarm subcommand \"unknown\". Accepted: queue, ingest.".to_string())
    );
    assert_eq!(
        run(&args(&["queu"])),
        Err(
            "unknown swarm subcommand \"queu\". Did you mean `queue`? Accepted: queue, ingest."
                .to_string()
        )
    );
    assert_eq!(run(&args(&[])), Ok(()));
    assert_eq!(run(&args(&["queue", "--help"])), Ok(()));
    assert_eq!(run(&args(&["ingest", "--help"])), Ok(()));
    assert_eq!(
        run(&args(&[
            "queue",
            "--root",
            "target/ripr/missing-swarm-queue-root",
            "--language",
            "python",
        ])),
        Err(
            "swarm queue root target/ripr/missing-swarm-queue-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                .to_string()
        )
    );
    assert_eq!(
        run(&args(&[
            "ingest",
            "--root",
            "target/ripr/missing-swarm-ingest-root",
            "--result",
            "agent-result.json",
        ])),
        Err(
            "swarm ingest root target/ripr/missing-swarm-ingest-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                .to_string()
        )
    );
}
