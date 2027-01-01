//! #21834: `ripr continue` calls a Rust gap closed only for an assertion the
//! test run can fail on. `ripr check` on the same tree never credited these.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

const CARGO_TOML: &str =
    "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\n";
const BASE: &str = "pub fn shipping(total: i32) -> i32 {\n    if total > 100 { 0 } else { 5 }\n}\n";
const TESTS: &str = "use shop::shipping;\n\n#[test]\nfn far_sides() {\n    assert_eq!(shipping(500), 0);\n    assert_eq!(shipping(5), 5);\n}\n";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
}

fn ripr(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(args)
        .args(["--root", "."])
        .current_dir(root)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))?;
    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

/// What `ripr continue` prints after a repair whose new test holds `body`.
fn finish_after(label: &str, body: &str) -> Result<String, String> {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-unrun-assertion-{label}-{}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    )));
    let root = fixture.0.as_path();
    for folder in ["src", "tests"] {
        std::fs::create_dir_all(root.join(folder)).map_err(|error| error.to_string())?;
    }
    write(root, "Cargo.toml", CARGO_TOML)?;
    write(root, ".gitignore", "/target\nCargo.lock\n")?;
    write(root, "src/lib.rs", BASE)?;
    write(root, "tests/shipping.rs", TESTS)?;
    fixture_git_ok(root, &["init", "-q", "--initial-branch=main"])?;
    for (key, value) in [
        ("user.email", "unrun@t.st"),
        ("user.name", "unrun"),
        ("core.autocrlf", "false"),
        ("commit.gpgsign", "false"),
    ] {
        fixture_git_ok(root, &["config", key, value])?;
    }
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
    let changed = BASE.replace("total > 100", "total >= 100");
    assert_ne!(changed, BASE, "the fixture edit must apply");
    write(root, "src/lib.rs", &changed)?;
    fixture_git_ok(root, &["commit", "-qam", "free from 100"])?;
    let start = ripr(root, &["repair"])?;
    assert!(
        start.contains("100 (equality boundary)"),
        "{label}: the repair must start on the boundary: {start}"
    );
    write(
        root,
        "tests/shipping.rs",
        &format!("{TESTS}\n#[test]\nfn shipping_boundary_test() {{\n{body}}}\n"),
    )?;
    let finish = ripr(root, &["continue"])?;
    assert!(
        finish.contains("weak -> "),
        "{label}: the finish must read the attempt: {finish}"
    );
    Ok(finish)
}

/// Each finish, run side by side: every case has its own repository.
fn finishes(cases: &[(&'static str, &'static str)]) -> Result<Vec<(String, String)>, String> {
    std::thread::scope(|scope| {
        let running: Vec<_> = cases
            .iter()
            .map(|(label, body)| (label, scope.spawn(move || finish_after(label, body))))
            .collect();
        running
            .into_iter()
            .map(|(label, handle)| {
                let finish = handle
                    .join()
                    .map_err(|_panic| format!("{label}: the case panicked"))??;
                Ok((label.to_string(), finish))
            })
            .collect()
    })
}

#[test]
fn an_assertion_that_never_runs_closes_no_gap() -> Result<(), String> {
    for (label, finish) in finishes(&[
        (
            "if-false",
            "    if false {\n        assert_eq!(shipping(100), 0);\n    }\n",
        ),
        (
            "after-return",
            "    return;\n    #[allow(unreachable_code)]\n    assert_eq!(shipping(100), 0);\n",
        ),
        (
            "uncalled-closure",
            "    let _check = || assert_eq!(shipping(100), 0);\n",
        ),
        (
            "empty-loop",
            "    for _ in 0..0 {\n        assert_eq!(shipping(100), 0);\n    }\n",
        ),
        (
            "beside-a-live-one",
            "    assert_eq!(shipping(500), 0);\n    if false {\n        let fee = shipping(100);\n        assert_eq!(fee, 0);\n    }\n",
        ),
    ])? {
        assert!(
            finish.contains("weak -> weak") && !finish.contains("-> exposed"),
            "{label}: the assertion never runs: {finish}"
        );
    }
    Ok(())
}

#[test]
fn an_assertion_whose_panic_is_thrown_away_closes_no_gap() -> Result<(), String> {
    for (label, finish) in finishes(&[
        (
            "caught",
            "    let _ = std::panic::catch_unwind(|| assert_eq!(shipping(100), 0));\n",
        ),
        (
            "unjoined",
            "    let _ = std::thread::spawn(|| assert_eq!(shipping(100), 0)).join();\n",
        ),
    ])? {
        assert!(
            finish.contains("weak -> weak") && !finish.contains("-> exposed"),
            "{label}: the test passes whatever the assertion does: {finish}"
        );
    }
    Ok(())
}

/// Controls: the same assertion where the test does run it and fails with it.
#[test]
fn an_assertion_the_test_runs_still_closes_the_gap() -> Result<(), String> {
    for (label, finish) in finishes(&[
        ("plain", "    assert_eq!(shipping(100), 0);\n"),
        (
            "if-true",
            "    if true {\n        assert_eq!(shipping(100), 0);\n    }\n",
        ),
        (
            "called-closure",
            "    let check = || assert_eq!(shipping(100), 0);\n    check();\n",
        ),
        // The statement that leaves is not there on every platform.
        (
            "platform-return",
            "    #[cfg(target_os = \"none\")]\n    return;\n    assert_eq!(shipping(100), 0);\n",
        ),
        (
            "platform-panic",
            "    #[cfg(target_os = \"none\")]\n    panic!(\"skipped\");\n    assert_eq!(shipping(100), 0);\n",
        ),
        // The dropped thread is heard through its channel or its flag.
        (
            "thread-with-channel",
            "    let (tx, rx) = std::sync::mpsc::channel();\n    std::thread::spawn(move || {\n        assert_eq!(shipping(100), 0);\n        tx.send(()).unwrap();\n    });\n    rx.recv().unwrap();\n",
        ),
        (
            "caught-with-flag",
            "    let mut done = false;\n    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {\n        assert_eq!(shipping(100), 0);\n        done = true;\n    }));\n    assert!(done);\n",
        ),
        (
            "function-below-return",
            "    check();\n    return;\n    fn check() {\n        assert_eq!(shipping(100), 0);\n    }\n",
        ),
    ])? {
        assert!(
            finish.contains("weak -> exposed"),
            "{label}: the assertion runs: {finish}"
        );
    }
    Ok(())
}
