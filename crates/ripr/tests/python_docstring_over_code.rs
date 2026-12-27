//! A docstring that takes the place of removed code is not the changed
//! behavior (#21458, RIPR-SPEC-0156). Cut down from flatten-dict's commit
//! 40974bfb, which moves a module's functions and leaves a docstring behind.
#![cfg(feature = "lang-python")]

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, SourceCurrentness, check_workspace_with_config};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const OLD: &str = "def size(k):\n    if k is None:\n        return 2\n    return 3\n";

/// The expression and currentness of every finding when `new` replaces `OLD`.
fn findings(new: &str) -> Result<Vec<(String, SourceCurrentness)>, String> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let project = Project(std::env::temp_dir().join(format!(
        "ripr-py-docstring-over-code-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &project.0;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    // As git writes it: the lines both sides open and end with are context.
    let (old, new_lines): (Vec<&str>, Vec<&str>) = (OLD.lines().collect(), new.lines().collect());
    let same = |pairs: &mut dyn Iterator<Item = (&&str, &&str)>| {
        pairs.take_while(|(left, right)| left == right).count()
    };
    let head = same(&mut old.iter().zip(&new_lines));
    let tail = same(&mut old[head..].iter().rev().zip(new_lines[head..].iter().rev()));
    let mut diff = format!(
        "diff --git a/sizes.py b/sizes.py\n--- a/sizes.py\n+++ b/sizes.py\n@@ -1,{} +1,{} @@\n",
        old.len(),
        new_lines.len()
    );
    for (mark, lines) in [
        (' ', &old[..head]),
        ('-', &old[head..old.len() - tail]),
        ('+', &new_lines[head..new_lines.len() - tail]),
        (' ', &old[old.len() - tail..]),
    ] {
        for line in lines {
            diff.push_str(&format!("{mark}{line}\n"));
        }
    }
    for (path, text) in [
        (
            "pyproject.toml",
            "[project]\nname = \"p\"\nversion = \"0\"\n",
        ),
        ("sizes.py", new),
        ("kept.py", OLD),
        (
            "tests/test_kept.py",
            "from kept import size\n\n\ndef test_size():\n    assert size(1) == 3\n",
        ),
        ("change.diff", diff.as_str()),
    ] {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(root.join("change.diff")),
            ..CheckInput::default()
        },
        &config,
    )?;
    Ok(report
        .findings
        .into_iter()
        .map(|finding| {
            (
                finding.probe.expression.trim().to_string(),
                finding.source_currentness,
            )
        })
        .collect())
}

#[test]
fn a_docstring_left_by_moved_code_has_no_finding() -> Result<(), String> {
    for docstring in [
        "\"\"\"Moved to `kept`.\"\"\"",
        "\"\"\"Moved.\n\nSee `kept`.\n\"\"\"",
    ] {
        let found = findings(&format!("{docstring}\nfrom kept import size\n"))?;
        // The old function is gone, and a removed function has no record.
        assert!(
            found.iter().all(|(text, _)| !text.contains("Moved")),
            "{docstring}: {found:?}"
        );
        assert!(
            !found
                .iter()
                .any(|(_, state)| *state == SourceCurrentness::CandidateCurrent),
            "{docstring}: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn code_under_a_new_docstring_keeps_its_own_record() -> Result<(), String> {
    let found = findings("def size(k):\n    \"\"\"The size.\"\"\"\n    return 3\n")?;
    assert!(
        found.contains(&("if k is None:".to_string(), SourceCurrentness::BaseDeleted)),
        "{found:?}"
    );
    assert!(
        found.iter().all(|(text, _)| !text.contains("The size")),
        "{found:?}"
    );
    // Code beside the docstring is still the changed behavior.
    let edited = findings(
        "def size(k):\n    \"\"\"The size.\"\"\"\n    if k is not None:\n        return 2\n    return 3\n",
    )?;
    assert!(
        edited.contains(&(
            "if k is not None:".to_string(),
            SourceCurrentness::CandidateCurrent
        )),
        "{edited:?}"
    );
    Ok(())
}
