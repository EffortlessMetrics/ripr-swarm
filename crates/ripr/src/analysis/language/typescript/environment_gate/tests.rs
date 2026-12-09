//! Unit tests for the environment-read recognizer (#17987).

use super::reads_environment;

#[test]
fn environment_reads_are_recognized_by_identifier_root() {
    for condition in [
        "process.env.RUN_SLOW",
        "!process.env.NEVER_SET_X",
        "process.platform === 'win32'",
        "process.version",
        "process.versions.node < '20'",
        "process.arch !== \"x64\"",
        "os.platform() === 'darwin'",
        "globalThis.process?.env?.CI",
        "flag && process . env . CI",
    ] {
        assert!(reads_environment(condition), "{condition}");
    }
    for condition in [
        "result.ok",
        "subprocess.env.X",
        "macos.platform()",
        "processed.environment",
        "process.exitCode",
        "n > 0",
    ] {
        assert!(!reads_environment(condition), "{condition}");
    }
}
