//! #21998: what a Python guided repair asks for is what it accepts.
//!
//! `if len(items) > 5:` was asked for at five items, then the finished test
//! was refused and six items were asked for. Each case here starts the repair
//! `ripr check` prints, writes exactly the assertions the `before` phase names,
//! and expects the first `ripr continue` to close the gap. The controls supply
//! less than was asked and must stay open.

#![cfg(feature = "lang-python")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An arm inserted whole: only a length that enters it reads differently.
const NEW_ARM: [&str; 2] = [
    "def size(items):\n    if len(items) == 1:\n        return \"one\"\n    return \"few\"\n",
    "def size(items):\n    if len(items) == 1:\n        return \"one\"\n    elif len(items) > 5:\n        return \"many\"\n    return \"few\"\n",
];
/// Old code moved behind a new condition: the length that stays out reads
/// differently, the one that enters does not.
const WRAPPED: [&str; 2] = [
    "def size(items):\n    label = \"many\"\n    return label\n",
    "def size(items):\n    label = \"few\"\n    if len(items) > 5:\n        label = \"many\"\n    return label\n",
];
/// The removed `return` is the old text of the new header line.
const WRAPPED_RETURN: [&str; 2] = [
    "def size(items):\n    return \"few\"\n",
    "def size(items):\n    if len(items) <= 5:\n        return \"few\"\n    return \"many\"\n",
];
const WRAPPED_INCLUSIVE: [&str; 2] = [
    "def size(items):\n    label = \"few\"\n    return label\n",
    "def size(items):\n    label = \"many\"\n    if len(items) <= 5:\n        label = \"few\"\n    return label\n",
];

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("mkdir {relative}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {relative}: {error}"))
}

/// A two-commit pytest repository whose only test passes two items.
fn repository([base, head]: [&str; 2]) -> Result<(TempRoot, PathBuf), String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ripr-21998-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir).map_err(|error| format!("create temp: {error}"))?;
    let guard = TempRoot(dir.clone());
    let root = dir.join("repo");
    write(
        &root,
        "pyproject.toml",
        "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n",
    )?;
    write(&root, "shop/__init__.py", "")?;
    write(&root, "shop/core.py", base)?;
    write(
        &root,
        "tests/test_core.py",
        "from shop.core import size\n\n\ndef test_size():\n    assert size([0, 1]) == \"few\"\n",
    )?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    for (key, value) in [
        ("core.autocrlf", "false"),
        ("commit.gpgsign", "false"),
        ("user.name", "fixture"),
        ("user.email", "fixture@example.invalid"),
    ] {
        fixture_git_ok(&root, &["config", key, value])?;
    }
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(&root, "shop/core.py", head)?;
    fixture_git_ok(&root, &["commit", "-q", "-am", "change"])?;
    Ok((guard, root))
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))
}

fn combined(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

/// The value after `flag` on the first line of `text` that holds `command`.
fn argument(text: &str, command: &str, flag: &str) -> Result<String, String> {
    text.lines()
        .find(|line| line.contains(command))
        .and_then(|line| {
            line.split_whitespace()
                .skip_while(|token| *token != flag)
                .nth(1)
        })
        .map(|token| token.trim_matches(['\'', '"']).to_string())
        .ok_or_else(|| format!("no `{command} ... {flag}` in:\n{text}"))
}

/// Starts the repair `ripr check` prints. Returns the attempt and the lengths
/// its `before` phase asks for.
fn start(root: &Path) -> Result<(String, Vec<usize>), String> {
    let root_arg = root.to_string_lossy().into_owned();
    let check = combined(&ripr(
        root,
        &["check", "--root", &root_arg, "--base", "HEAD~1"],
    )?);
    let gap = argument(&check, "ripr agent repair --gap-id ", "--gap-id")?;
    let before = ripr(
        root,
        &[
            "agent", "repair", "--gap-id", &gap, "--base", "HEAD~1", "--root", &root_arg,
            "--phase", "before",
        ],
    )?;
    let text = combined(&before);
    if !before.status.success() {
        return Err(format!("before phase failed:\n{text}"));
    }
    let asked = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("missing discriminator: "))
        .ok_or_else(|| format!("nothing is asked for:\n{text}"))?;
    let lengths = asked
        .strip_prefix("len(items) == ")
        .ok_or_else(|| format!("unexpected request `{asked}`"))?
        .trim_end_matches(", one assertion each")
        .split(" and ")
        .map(|length| {
            length
                .parse()
                .map_err(|error| format!("length in `{asked}`: {error}"))
        })
        .collect::<Result<_, _>>()?;
    let attempt = argument(&text, "Next, after the test edit: ", "--attempt")?;
    Ok((attempt, lengths))
}

/// Adds one exact assertion per length to the test, commits it, and continues.
fn finish(root: &Path, attempt: &str, lengths: &[usize]) -> Result<Output, String> {
    let path = root.join("tests/test_core.py");
    let mut test = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    for length in lengths {
        let items = (0..*length)
            .map(|item| item.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let result = if *length > 5 { "many" } else { "few" };
        test.push_str(&format!("    assert size([{items}]) == \"{result}\"\n"));
    }
    write(root, "tests/test_core.py", &test)?;
    fixture_git_ok(root, &["commit", "-q", "-am", "test"])?;
    let root_arg = root.to_string_lossy().into_owned();
    ripr(
        root,
        &["continue", "--root", &root_arg, "--attempt", attempt],
    )
}

#[test]
fn the_lengths_a_repair_asks_for_close_it_in_one_round() -> Result<(), String> {
    for (name, sources, expected) in [
        ("a new arm", NEW_ARM, vec![6]),
        ("a wrapped strict arm", WRAPPED, vec![5, 6]),
        ("a wrapped inclusive arm", WRAPPED_INCLUSIVE, vec![5, 6]),
        ("a wrapped return", WRAPPED_RETURN, vec![5, 6]),
    ] {
        let (_guard, root) = repository(sources)?;
        let (attempt, asked) = start(&root)?;
        assert_eq!(asked, expected, "{name}");
        let after = finish(&root, &attempt, &asked)?;
        let text = combined(&after);
        assert!(after.status.success(), "{name}:\n{text}");
        assert!(
            text.contains("closed: weakly_exposed -> exposed"),
            "{name}:\n{text}"
        );
    }
    Ok(())
}

#[test]
fn a_test_that_supplies_less_than_was_asked_stays_open() -> Result<(), String> {
    for (name, sources, supplied, left) in [
        // Five items run the old code of a new arm.
        ("a new arm", NEW_ARM, 5, "`len(items) == 6`"),
        // Six items get the old value here.
        ("a wrapped strict arm", WRAPPED, 6, "`len(items) == 5`"),
        // Five items get the old value here.
        (
            "a wrapped inclusive arm",
            WRAPPED_INCLUSIVE,
            5,
            "`len(items) == 6`",
        ),
    ] {
        let (_guard, root) = repository(sources)?;
        let (attempt, _) = start(&root)?;
        let after = finish(&root, &attempt, &[supplied])?;
        let text = combined(&after);
        assert!(!after.status.success(), "{name}:\n{text}");
        assert!(
            text.contains("still reads `weakly_exposed`") && text.contains(left),
            "{name}:\n{text}"
        );
    }
    Ok(())
}
