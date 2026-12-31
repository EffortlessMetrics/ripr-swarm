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
    ripr(root, "check")
}

fn ripr(root: &Path, command: &str) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args([command, "--root", "."])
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

/// A test under `tests/` that runs the program, which pilot does not match to
/// the code in `main`.
const PROGRAM_TEST: &str = "#[test]
fn prints_few() {
    let output = std::process::Command::new(env!(\"CARGO_BIN_EXE_tool\")).output().unwrap();
    assert_eq!(output.stdout, b\"few\\n\");
}
";

/// The terminal text, the written report and the summary JSON of one run.
fn pilot(root: &Path) -> Result<[String; 3], String> {
    let terminal = ripr(root, "pilot")?;
    let read = |name: &str| {
        std::fs::read_to_string(root.join("target/ripr/pilot").join(name))
            .map_err(|error| format!("read {name}: {error}"))
    };
    Ok([
        terminal,
        read("pilot-summary.md")?,
        read("pilot-summary.json")?,
    ])
}

#[test]
fn pilot_asks_for_a_test_that_runs_the_program_when_main_changed() -> Result<(), String> {
    for (label, program_test) in [("pilot", None), ("pilot-run", Some(PROGRAM_TEST))] {
        let root = program(label, "", "n > 5", "n >= 5")?;
        if let Some(text) = program_test {
            std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
            std::fs::write(root.join("tests/run.rs"), text).map_err(|error| error.to_string())?;
        }
        let [terminal, report, summary] = pilot(&root)?;
        for expected in [
            "test to add: one under `tests/` that runs the program",
            "Next, by hand: if no test runs the program on it yet, add one under `tests/` that reaches src/main.rs:",
        ] {
            if !terminal.contains(expected) {
                return Err(format!("{label}: expected `{expected}` in:\n{terminal}"));
            }
        }
        for (surface, text) in [
            ("terminal", &terminal),
            ("report", &report),
            ("summary", &summary),
        ] {
            if !text.contains("a test runs this program, it does not call `main`") {
                return Err(format!("{label}: {surface} does not say why:\n{text}"));
            }
            for refused in [
                "one that calls `main`",
                "seen calling `main`",
                "add a test for `src/main.rs::main`",
            ] {
                if text.contains(refused) {
                    return Err(format!("{label}: {surface} says `{refused}`:\n{text}"));
                }
            }
        }
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[test]
fn pilot_keeps_its_words_for_another_function_of_the_binary() -> Result<(), String> {
    let root = program("pilot-other", "", "n > 2", "n >= 2")?;
    let [terminal, ..] = pilot(&root)?;
    for expected in [
        "no test is seen calling `label`",
        "one that calls `label`",
        "add a test for `src/main.rs::label`",
    ] {
        if !terminal.contains(expected) {
            return Err(format!("expected `{expected}` in:\n{terminal}"));
        }
    }
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())
}
