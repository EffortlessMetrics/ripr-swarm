//! A change in the `main` of a binary asks for a test that runs the program,
//! not for one that calls `main` (#23112).

use std::path::{Path, PathBuf};
use std::process::Command;

const HELPER_TEST: &str = "
#[cfg(test)]
mod tests {
    #[test]
    fn few() { assert_eq!(super::label(1), \"few\"); }
}
";

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("start git: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// A binary with one helper, `tests` appended to it, and an uncommitted edit
/// that replaces `from` by `to`.
fn program(label: &str, tests: &str, from: &str, to: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!("ripr-23112-{label}-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())
    };
    let source = format!(
        "fn label(n: u32) -> &'static str {{
    if n > 2 {{ \"many\" }} else {{ \"few\" }}
}}

fn main() {{
    let n = std::env::args().count() as u32;
    if n > 5 {{
        std::process::exit(2);
    }}
    println!(\"{{}}\", label(n));
}}
{tests}"
    );
    write(
        "Cargo.toml",
        "[package]\nname = \"tool\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write("src/main.rs", &source)?;
    git(&root, &["init", "-q", "-b", "main", "."])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    let edited = source.replace(from, to);
    if edited == source {
        return Err(format!("{label}: `{from}` is not in the source"));
    }
    write("src/main.rs", &edited)?;
    Ok(root)
}

fn check(root: &Path) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root", "."])
        .current_dir(root)
        .output()
        .map_err(|error| format!("start ripr: {error}"))?;
    // The report wraps a long step, so the words are compared without breaks.
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

const RUN_THE_PROGRAM: &str =
    "add one under `tests/` that runs it and checks its output or exit code";

#[test]
fn a_change_in_main_asks_for_a_test_that_runs_the_program() -> Result<(), String> {
    for (label, tests) in [("untouched", ""), ("helper", HELPER_TEST)] {
        let root = program(label, tests, "n > 5", "n >= 5")?;
        let text = check(&root)?;
        if !text.contains(RUN_THE_PROGRAM) {
            return Err(format!("{label}: expected `{RUN_THE_PROGRAM}` in:\n{text}"));
        }
        for refused in [
            "first Rust test for `main`",
            "call the function",
            "add a co-located test",
            "add co-located tests",
        ] {
            if text.contains(refused) {
                return Err(format!("{label}: did not expect `{refused}` in:\n{text}"));
            }
        }
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[test]
fn a_change_in_another_function_of_the_binary_keeps_its_step() -> Result<(), String> {
    for (label, tests) in [("other", ""), ("tested", HELPER_TEST)] {
        let root = program(label, tests, "n > 2", "n >= 2")?;
        let text = check(&root)?;
        if text.contains(RUN_THE_PROGRAM) || !text.contains("label") {
            return Err(format!("{label}: `label` can be called by a test:\n{text}"));
        }
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    Ok(())
}
