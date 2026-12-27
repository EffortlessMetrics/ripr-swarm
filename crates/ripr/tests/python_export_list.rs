//! Public-API cases for an `__all__` edit (#20256): listing one more name is not a
//! finding, and any edit that may do more keeps its own.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-python-export-list-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The changed text of each finding, sorted, when `sizes.py` goes from `old` to `new`.
fn findings(old: &str, new: &str) -> Result<Vec<String>, String> {
    let scratch = Scratch::create()?;
    scratch.write("sizes.py", new)?;
    scratch.write(
        "tests/test_sizes.py",
        "import sizes\n\n\ndef test_first():\n    assert sizes.first() == 1\n",
    )?;
    let count = |text: &str| text.lines().count();
    let side = |mark: char, text: &str| -> String {
        text.lines().map(|line| format!("{mark}{line}\n")).collect()
    };
    // The shared first and last lines are context, so the diff is the edit.
    let shared = old
        .lines()
        .zip(new.lines())
        .take_while(|(old, new)| old == new)
        .count();
    let rest = |text: &str| -> Vec<String> {
        text.lines().skip(shared).map(ToString::to_string).collect()
    };
    let (old_rest, new_rest) = (rest(old), rest(new));
    let tail = old_rest
        .iter()
        .rev()
        .zip(new_rest.iter().rev())
        .take_while(|(old, new)| old == new)
        .count();
    let context: String = old
        .lines()
        .take(shared)
        .map(|line| format!(" {line}\n"))
        .collect();
    let removed = side('-', &old_rest[..old_rest.len() - tail].join("\n"));
    let added = side('+', &new_rest[..new_rest.len() - tail].join("\n"));
    let after = side(' ', &old_rest[old_rest.len() - tail..].join("\n"));
    let start = |lines: usize| usize::from(lines > 0);
    let diff = format!(
        "diff --git a/sizes.py b/sizes.py\n--- a/sizes.py\n+++ b/sizes.py\n@@ -{},{} +{},{} @@\n{context}{removed}{added}{after}",
        start(count(old)),
        count(old),
        start(count(new)),
        count(new),
    );
    scratch.write("change.diff", &diff)?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    let mut texts: Vec<String> = findings
        .iter()
        .filter_map(|finding| finding["probe"]["expression"].as_str())
        .map(|text| text.trim().to_string())
        .collect();
    texts.sort();
    Ok(texts)
}

/// Functions the lists below may name.
const BODY: &str = "\n\ndef first():\n    return 1\n\n\ndef second():\n    return 2\n";

fn edit(old: &str, new: &str) -> Result<Vec<String>, String> {
    findings(&format!("{old}{BODY}"), &format!("{new}{BODY}"))
}

const ONE: &str = "__all__ = [\n    \"first\",\n]\n";
const TWO: &str = "__all__ = [\n    \"first\",\n    \"second\",\n]\n";

#[test]
fn listing_one_more_name_is_not_a_finding() -> Result<(), String> {
    for (name, old, new) in [
        ("a line of its own", ONE, TWO),
        (
            "on one line",
            "__all__ = [\"first\"]\n",
            "__all__ = [\"first\", \"second\"]\n",
        ),
        (
            "an added statement",
            "__all__ = (\"first\",)\n",
            "__all__ = (\"first\",)\n__all__ += (\"second\",)\n",
        ),
        ("a reflow", "__all__ = [\"first\", \"second\"]\n", TWO),
        (
            "a tuple added to a list",
            "__all__ = [\"first\"]\n",
            "__all__ = [\"first\"]\n__all__ += (\"second\",)\n",
        ),
        (
            "an annotated list",
            "__all__: list[str] = [\"first\"]\n",
            "__all__: list[str] = [\"first\", \"second\"]\n",
        ),
    ] {
        assert_eq!(edit(old, new)?, Vec::<String>::new(), "{name}");
    }
    Ok(())
}

#[test]
fn a_new_function_is_the_finding_not_its_export() -> Result<(), String> {
    let first = "\n\ndef first():\n    return 1\n";
    let second = "\n\ndef second():\n    return 2\n";
    let new = format!("{TWO}{second}{first}");
    assert_eq!(findings(&format!("{ONE}{first}"), &new)?, ["return 2"]);
    // A file that is new as a whole hides nothing a star import used to bind.
    assert_eq!(findings("", &new)?, ["return 1", "return 2"]);
    Ok(())
}

#[test]
fn code_removed_where_an_export_line_now_stands_keeps_its_finding() -> Result<(), String> {
    let list = "__all__ = [\"first\"]\n";
    let old = format!("{list}STRICT = True\nMODE = 1\n");
    let new = format!("{list}__all__ += [\"second\"]\nMODE = 2\n");
    assert_eq!(edit(&old, &new)?, ["MODE = 2", "STRICT = True"]);
    // A quiet line above the export line does not hide the removed code either.
    for above in ["from os import sep", "# also second", ""] {
        let old = format!("{list}STRICT = True\n");
        let new = format!("{list}{above}\n__all__ += [\"second\"]\n");
        assert_eq!(edit(&old, &new)?, ["STRICT = True"], "{above}");
    }
    // The mirror: code that lands on a removed export line is new code.
    let old = format!("{list}__all__ += [\"second\"]\nMODE = 1\n");
    let new = "__all__ = [\"first\", \"second\"]\nSTRICT = True\nMODE = 2\n";
    assert_eq!(edit(&old, new)?, ["MODE = 2", "STRICT = True"]);
    Ok(())
}

#[test]
fn an_export_edit_that_may_do_more_keeps_its_finding() -> Result<(), String> {
    let read = "\nfor name in __all__:\n    print(name)\n";
    for (name, old, new, text) in [
        (
            "a removed name",
            TWO.to_string(),
            ONE.to_string(),
            "\"second\",",
        ),
        (
            "a replaced name",
            ONE.to_string(),
            ONE.replace("first", "second"),
            "\"second\",",
        ),
        (
            "a list the module reads",
            format!("{ONE}{read}"),
            format!("{TWO}{read}"),
            "\"second\",",
        ),
        (
            "a second list that drops a name",
            ONE.to_string(),
            format!("{ONE}__all__ = [\"second\"]\n"),
            "__all__ = [\"second\"]",
        ),
        (
            "a list named in a comment",
            format!("# see __all__\n{ONE}"),
            format!("# see __all__\n{TWO}"),
            "\"second\",",
        ),
        (
            "a list in a branch",
            "if True:\n    __all__ = [\"first\"]\n".to_string(),
            "if True:\n    __all__ = [\"first\", \"second\"]\n".to_string(),
            "__all__ = [\"first\", \"second\"]",
        ),
        (
            "a computed list",
            "__all__ = sorted([\"first\"])\n".to_string(),
            "__all__ = sorted([\"first\", \"second\"])\n".to_string(),
            "__all__ = sorted([\"first\", \"second\"])",
        ),
        (
            "a first list",
            "LIMIT = 1\n".to_string(),
            "LIMIT = 1\n__all__ = [\"first\"]\n".to_string(),
            "__all__ = [\"first\"]",
        ),
        (
            "a list added to a tuple",
            "__all__ = (\"first\",)\n".to_string(),
            "__all__ = (\"first\",)\n__all__ += [\"second\"]\n".to_string(),
            "__all__ += [\"second\"]",
        ),
        (
            "a list added to an annotated tuple",
            "__all__: tuple = (\"first\",)\n".to_string(),
            "__all__: tuple = (\"first\",)\n__all__ += [\"second\"]\n".to_string(),
            "__all__ += [\"second\"]",
        ),
        (
            "a changed annotation",
            "__all__: list = [\"first\"]\n".to_string(),
            "__all__: print(1) = [\"first\", \"second\"]\n".to_string(),
            "__all__: print(1) = [\"first\", \"second\"]",
        ),
        (
            "a second target",
            "names = __all__ = [\"first\"]\n".to_string(),
            "names = __all__ = [\"first\", \"second\"]\n".to_string(),
            "names = __all__ = [\"first\", \"second\"]",
        ),
        (
            "another statement on the line",
            "__all__ = [\"first\"]; LIMIT = 1\n".to_string(),
            "__all__ = [\"first\", \"second\"]; LIMIT = 1\n".to_string(),
            "__all__ = [\"first\", \"second\"]; LIMIT = 1",
        ),
        (
            "another list",
            ONE.replace("__all__", "NAMES"),
            TWO.replace("__all__", "NAMES"),
            "\"second\",",
        ),
    ] {
        assert_eq!(edit(&old, &new)?, [text], "{name}");
    }
    Ok(())
}

/// tox adds an entry beside most new imports (#21499).
#[test]
fn a_module_listed_for_lazy_import_is_not_a_finding() -> Result<(), String> {
    let list = |items: &str| format!("__lazy_modules__ = [\n    \"os\",\n{items}]\n\nimport os\n");
    let more = list("    \"copy\",\n");
    for (name, old, new) in [
        ("an added entry", list(""), more.clone()),
        ("a removed entry", more.clone(), list("")),
        ("the first list", "import os\n".to_string(), more.clone()),
    ] {
        let found = edit(&old, &new)?;
        assert!(found.is_empty(), "{name}: {found:?}");
    }
    for (name, new) in [
        (
            "code that reads the list",
            format!("{more}print(__lazy_modules__)\n"),
        ),
        ("a computed entry", list("    os.name,\n")),
        (
            "a list with a second name",
            more.replace("__lazy_modules__ =", "__lazy_modules__ = LIMIT ="),
        ),
        ("another list", more.replace("__lazy_modules__", "MODULES")),
    ] {
        let old = new
            .replace("    \"copy\",\n", "")
            .replace("    os.name,\n", "");
        let found = edit(&old, &new)?;
        assert_eq!(found.len(), 1, "{name}: {found:?}");
    }
    Ok(())
}

/// packaging #1611: `__dir__` lists the same names again, so it does not act
/// on a new one. Any other reader keeps the finding.
#[test]
fn a_dir_function_that_returns_the_list_does_not_make_an_entry_a_finding() -> Result<(), String> {
    let with = |list: &str, reader: &str| format!("{list}\n\n{reader}\n");
    let dir = "def __dir__() -> list[str]:\n    return __all__";
    assert_eq!(
        edit(&with(ONE, dir), &with(TWO, dir))?,
        Vec::<String>::new()
    );
    let other = "def __dir__() -> list[str]:\n    return __all__ + [\"x\"]";
    assert_eq!(edit(&with(ONE, other), &with(TWO, other))?.len(), 1);
    Ok(())
}
