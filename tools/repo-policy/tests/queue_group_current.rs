//! Execute the queue phase guard's real Bash and production boundary controls.
//! The fixture GitHub API is local; no credentials or hosted calls are used.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::Command;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Run Python on the harness and return its stdout.
fn python(arguments: &[&str]) -> Result<String, Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // A hang guard, not a speed limit (#11602). It stays under nextest's local
    // ten-minute limit so a hang still reports the Python output.
    let output = Command::new("/usr/bin/timeout")
        .args(["--kill-after=2s", "540s", "python3"])
        .args(arguments)
        .current_dir(root)
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "native queue phase controls failed: {:?}\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(stdout)
}

/// One Rust test per Python test class. The macro makes the roster and the tests
/// the same list, so a class cannot be on the roster without a test that runs it.
macro_rules! class_controls {
    ($($test:ident => $class:literal,)+) => {
        const CLASSES: &[&str] = &[$($class),+];

        $(
            #[test]
            fn $test() -> TestResult {
                python(&["tools/ci/test_queue_group_current.py", $class, "-v"])?;
                Ok(())
            }
        )+
    };
}

class_controls! {
    queue_group_current_ref_and_phase_controls => "QueueGroupCurrent",
    queue_group_current_superseded_sweep_controls => "SupersededSweep",
    queue_group_current_predecessor_result_controls => "QueuePredecessorResult",
}

/// Ask unittest itself which classes hold tests, so a new class, however it is
/// declared or inherited, fails here until it has a Rust test.
#[test]
fn every_python_test_class_has_a_rust_test() -> TestResult {
    let discovery = r#"
import shutil, sys, unittest
sys.path.insert(0, "tools/ci")
sys.dont_write_bytecode = True
import test_queue_group_current as controls
shutil.rmtree(controls.SUITE)
def classes(suite):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            yield from classes(item)
        else:
            yield type(item).__name__
print("\n".join(sorted(set(classes(unittest.defaultTestLoader.loadTestsFromModule(controls))))))
"#;
    let discovered = python(&["-c", discovery])?;
    let mut covered = CLASSES.to_vec();
    covered.sort_unstable();
    assert_eq!(
        discovered.lines().collect::<Vec<_>>(),
        covered,
        "Python test classes and the Rust tests that run them differ"
    );
    Ok(())
}
