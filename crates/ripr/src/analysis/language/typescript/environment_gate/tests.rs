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
        // A keyword operator before the root still ends at a token boundary.
        "'CI' in process.env",
        "typeof process.env.CI === 'string'",
        "void process.env.CI",
        "process ?. env ?. CI",
        "await process.env.CI",
        "a ? process.env.X : y",
        "flag &&\n\tprocess\n  .env.CI",
        "os.platform () === 'win32'",
        "os\n  .platform\n  ()",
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
        "inprocess.env",
        "typeofprocess.env",
    ] {
        assert!(!reads_environment(condition), "{condition}");
    }
}
