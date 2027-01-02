//! RIPR-SPEC-0348 Rule 11 (#23485): Python lines that only `black` or a style
//! rule rewrote give no finding, and a real change beside them keeps its own.
#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use std::path::PathBuf;

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The new-side lines with a finding after `old` became `new`, in a diff that
/// replaces the whole file. A finding on a removed line counts as line 0.
fn lines_with_a_finding(name: &str, old: &str, new: &str) -> Result<Vec<usize>, String> {
    let root = TempRoot(
        std::env::temp_dir().join(format!("ripr-py-format-{name}-{}", std::process::id())),
    );
    std::fs::create_dir_all(&root.0).map_err(|error| error.to_string())?;
    let side = |mark: char, text: &str| -> String {
        text.lines().map(|line| format!("{mark}{line}\n")).collect()
    };
    let diff = format!(
        "diff --git a/app.py b/app.py\n--- a/app.py\n+++ b/app.py\n@@ -1,{} +1,{} @@\n{}{}",
        old.lines().count(),
        new.lines().count(),
        side('-', old),
        side('+', new)
    );
    for (path, text) in [("app.py", new), ("change.diff", &diff)] {
        std::fs::write(root.0.join(path), text).map_err(|error| error.to_string())?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let output = check_workspace_with_config(
        CheckInput {
            root: root.0.clone(),
            diff_file: Some(root.0.join("change.diff")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let mut lines: Vec<usize> = output
        .findings
        .iter()
        .map(|finding| match finding.base_line {
            Some(_) => 0,
            None => finding.probe.location.line,
        })
        .collect();
    lines.sort_unstable();
    lines.dedup();
    Ok(lines)
}

const OLD: &str = "\
import os


def label(name, sizes, limit=5):
    if not name in sizes:
        return None
    size = sizes[name]
    if (size > limit):
        return 'large ' + name
    else:
        return max(size, len(name), 1)


class Store:
    def open(self, path):
        self.path = os.path.join('base', path)
        self.size = 0; self.name = u'x'
        return self
";

const NEW: &str = "\
import os


def label(name, sizes, limit=5):
    if name not in sizes:
        return
    size = sizes[name]
    if size > limit:
        return \"large \" + name
    return max(
        size,
        len(name),
        1,
    )


class Store:
    def open(self, path):
        self.path = os.path.join(\"base\", path)
        self.size = 0
        self.name = \"x\"
        return self
";

#[test]
fn a_file_only_a_formatter_rewrote_gives_no_finding() -> Result<(), String> {
    assert_eq!(lines_with_a_finding("on", OLD, NEW)?, Vec::<usize>::new());
    assert_eq!(lines_with_a_finding("off", NEW, OLD)?, Vec::<usize>::new());
    Ok(())
}

#[test]
fn a_change_of_meaning_beside_a_rewrite_keeps_its_finding() -> Result<(), String> {
    for (at, from, to, line) in [
        ("limit", "size > limit", "size >= limit", 8),
        ("text", "\"large \"", "\"Large \"", 8),
        ("argument", "        1,\n", "        2,\n", 10),
        ("negated", "name not in", "name in", 5),
        ("field", "self.size = 0", "self.size = 1", 19),
    ] {
        let new = NEW.replace(from, to);
        assert_ne!(new, NEW, "{at}");
        let mut lines = lines_with_a_finding(at, OLD, &new)?;
        lines.retain(|line| *line > 0);
        assert!(
            !lines.is_empty() && lines.iter().all(|found| (line..line + 5).contains(found)),
            "{at}: {lines:?}"
        );
    }
    Ok(())
}

/// What `pyupgrade` rewrites is the same code, an edited text is not.
#[test]
fn a_file_only_pyupgrade_rewrote_gives_no_finding() -> Result<(), String> {
    let old = "class Store(object):\n    def __init__(self, path):\n        super(Store, self).__init__()\n        self.path = path\n\n    def name(self, n):\n        return '{}/{:02}'.format(self.path, n)\n\n    def read(self):\n        try:\n            return open(self.path).read()\n        except IOError as error:\n            raise ValueError('no {0}: {1}'.format(self.path, error))\n";
    let new = "class Store:\n    def __init__(self, path):\n        super().__init__()\n        self.path = path\n\n    def name(self, n):\n        return f\"{self.path}/{n:02}\"\n\n    def read(self):\n        try:\n            return open(self.path).read()\n        except OSError as error:\n            raise ValueError(f\"no {self.path}: {error}\")\n";
    assert_eq!(
        lines_with_a_finding("upgrade", old, new)?,
        Vec::<usize>::new()
    );
    assert_eq!(
        lines_with_a_finding("downgrade", new, old)?,
        Vec::<usize>::new()
    );
    let edited = new.replace(":02}", ":03}").replace("no {self", "bad {self");
    assert_eq!(lines_with_a_finding("edited", old, &edited)?, [7, 12, 13]);
    Ok(())
}
