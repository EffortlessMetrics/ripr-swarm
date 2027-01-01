//! The body of a class written directly in a function belongs to that
//! function: a test of the function is related, and the line earns no result
//! credit (#23276, RIPR-SPEC-0238).
#![cfg(feature = "lang-python")]

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, ExposureClass, check_workspace_with_config};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the finding on the line that reads `NEW`, what it says is
/// missing, and how many tests it relates.
fn finding(files: &[(&str, &str)]) -> Result<(ExposureClass, String, usize), String> {
    let (_, class, missing, related) = findings(files)?
        .into_iter()
        .next()
        .ok_or_else(|| format!("no finding for the changed line of {files:?}"))?;
    Ok((class, missing, related))
}

/// The same with its file, for the first line that reads `NEW` in each file.
type Found = (PathBuf, ExposureClass, String, usize);

fn findings(files: &[(&str, &str)]) -> Result<Vec<Found>, String> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let project = Project(std::env::temp_dir().join(format!(
        "ripr-py-local-class-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &project.0;
    let mut diff = String::new();
    for (path, text) in files {
        let file = root.join(path);
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        std::fs::write(&file, text).map_err(|error| format!("write {path}: {error}"))?;
        if let Some((index, line)) = text
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains("NEW"))
        {
            let old = line.replace("NEW", "OLD");
            let at = index + 1;
            diff.push_str(&format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{at} +{at} @@\n-{old}\n+{line}\n"
            ));
        }
    }
    let patch = root.join("change.diff");
    std::fs::write(&patch, diff).map_err(|error| error.to_string())?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(patch),
            ..CheckInput::default()
        },
        &config,
    )?;
    Ok(report
        .findings
        .iter()
        .filter(|finding| finding.probe.expression.contains("NEW"))
        .map(|finding| {
            (
                finding.probe.location.file.clone(),
                finding.class.clone(),
                finding.missing.join(" "),
                finding.related_tests.len(),
            )
        })
        .collect())
}

const TEST: &str =
    "from rows import describe\n\n\ndef test_describe():\n    assert describe(1) == 2\n";

#[test]
fn given_a_class_written_in_a_function_then_the_test_is_related_without_credit()
-> Result<(), String> {
    let cases: &[(&str, &str)] = &[
        (
            "the function returns the attribute the line stores",
            "def describe(n):\n    class Row:\n        size = n + int(\"NEW\" == \"NEW\")\n\n    return Row.size\n",
        ),
        (
            "the function never uses the class",
            "def describe(n):\n    class Row:\n        size = n + int(\"NEW\" == \"NEW\")\n\n    return 2\n",
        ),
        (
            "the function reads another attribute of an instance",
            "def describe(n):\n    class Row:\n        size = n + int(\"NEW\" == \"NEW\")\n        other = 2\n\n    return Row().other\n",
        ),
        (
            "the class has a base and nothing uses it",
            "def describe(n):\n    class Row(Exception):\n        size = n + int(\"NEW\" == \"NEW\")\n\n    return 2\n",
        ),
        (
            "an annotated line of a decorated class",
            "def keep(made):\n    return made\n\n\ndef describe(n):\n    @keep\n    class Row:\n        size: int = n + int(\"NEW\" == \"NEW\")\n\n    return Row.size\n",
        ),
        (
            "in a function inside the class that has no owner of its own",
            "def describe(n):\n    class Row:\n        if n:\n            class Inner:\n                def get(self):\n                    return n + int(\"NEW\" == \"NEW\")\n\n    return 2\n",
        ),
        (
            "on the line that opens the class",
            "def base(n):\n    return object\n\n\ndef describe(n):\n    class Row(base(n + int(\"NEW\" == \"NEW\"))):\n        size = 2\n\n    return Row.size\n",
        ),
        (
            "a class after the function has returned",
            "def describe(n):\n    return 2\n\n    class Row:\n        size = n + int(\"NEW\" == \"NEW\")\n",
        ),
    ];
    for (name, source) in cases {
        let (class, missing, related) =
            finding(&[("rows.py", source), ("tests/test_rows.py", TEST)])?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{name}: {missing}");
        assert!(
            missing.contains("part of the class `Row` written inside it")
                && missing.contains("ripr does not follow"),
            "{name}: {missing}"
        );
        assert!(related >= 1, "{name}: {missing}");
    }
    // In a method of a class at the top of the file, called by the test.
    let (class, missing, related) = finding(&[
        (
            "rows.py",
            "class Maker:\n    def make(self, n):\n        class Row:\n            size = n + int(\"NEW\" == \"NEW\")\n\n        return Row.size\n",
        ),
        (
            "tests/test_rows.py",
            "from rows import Maker\n\n\ndef test_make():\n    assert Maker().make(1) == 2\n",
        ),
    ])?;
    assert_eq!(class, ExposureClass::WeaklyExposed, "{missing}");
    assert!(
        missing.contains("the class `Row` written inside"),
        "{missing}"
    );
    assert_eq!(related, 1, "{missing}");
    Ok(())
}

#[test]
fn given_a_class_body_line_with_an_effect_then_no_credit_is_given() -> Result<(), String> {
    // A plain statement of the function that prints earns credit from a test
    // that reads the output; the same line in a class body does not, whether
    // the class runs or stands after a `return`.
    let test = "from rows import describe\n\n\ndef test_describe(capsys):\n    describe(1)\n    assert capsys.readouterr().out == \"2\\n\"\n";
    let plain = "def describe(n):\n    print(n + int(\"NEW\" == \"NEW\"))\n    return 2\n";
    let (class, missing, _) = finding(&[("rows.py", plain), ("tests/test_rows.py", test)])?;
    assert_eq!(class, ExposureClass::Exposed, "{missing}");
    for source in [
        "def describe(n):\n    class Row:\n        print(n + int(\"NEW\" == \"NEW\"))\n\n    return 2\n",
        "def describe(n):\n    print(2)\n    return 2\n\n    class Row:\n        print(n + int(\"NEW\" == \"NEW\"))\n",
    ] {
        let (class, missing, related) =
            finding(&[("rows.py", source), ("tests/test_rows.py", test)])?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{source}: {missing}");
        assert!(
            missing.contains("the class `Row` written inside"),
            "{source}: {missing}"
        );
        assert_eq!(related, 1, "{source}: {missing}");
    }
    Ok(())
}

#[test]
fn given_a_class_under_a_block_then_the_reading_is_unchanged() -> Result<(), String> {
    // A class under a block was never an owner of its own: the line is read
    // as a statement of the function, as before.
    let (class, missing, related) = finding(&[
        (
            "rows.py",
            "def describe(n):\n    if n:\n        class Row:\n            size = n + int(\"NEW\" == \"NEW\")\n\n        return Row.size\n    return 0\n",
        ),
        ("tests/test_rows.py", TEST),
    ])?;
    assert_eq!(class, ExposureClass::Exposed, "{missing}");
    assert_eq!(related, 1, "{missing}");
    // A method of the class keeps its own owner, and a function no test
    // calls keeps `no_static_path`.
    for source in [
        "def describe(n):\n    class Row:\n        def get(self):\n            return n + int(\"NEW\" == \"NEW\")\n\n    return 2\n",
        "def other(n):\n    class Row:\n        size = n + int(\"NEW\" == \"NEW\")\n\n    return Row.size\n\n\ndef describe(n):\n    return 2\n",
    ] {
        let (class, missing, _) = finding(&[("rows.py", source), ("tests/test_rows.py", TEST)])?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{source}: {missing}");
        assert!(
            !missing.contains("the class `Row` written inside"),
            "{source}: {missing}"
        );
    }
    Ok(())
}

#[test]
fn given_a_removed_class_body_line_then_no_credit_is_given() -> Result<(), String> {
    // The removed line stood in the class; the function is renamed in the
    // same change, so the old file names it differently.
    for (old_def, new_def) in [
        ("def describe(n):", "def describe(n):"),
        ("def descr(n):", "def describe(n):"),
    ] {
        let source =
            format!("{new_def}\n    class Row:\n        size = 2\n\n    return Row.size\n");
        let removed = "        extra = n + int(\"NEW\" == \"NEW\")";
        let diff = if old_def == new_def {
            format!(
                "diff --git a/rows.py b/rows.py\n--- a/rows.py\n+++ b/rows.py\n@@ -1,6 +1,5 @@\n {new_def}\n     class Row:\n-{removed}\n         size = 2\n \n     return Row.size\n"
            )
        } else {
            format!(
                "diff --git a/rows.py b/rows.py\n--- a/rows.py\n+++ b/rows.py\n@@ -1,6 +1,5 @@\n-{old_def}\n+{new_def}\n     class Row:\n-{removed}\n         size = 2\n \n     return Row.size\n"
            )
        };
        let found = check(&[("rows.py", &source), ("tests/test_rows.py", TEST)], &diff)?;
        let removed_line: Vec<_> = found
            .iter()
            .filter(|(expression, _, _)| expression.contains("NEW"))
            .collect();
        assert_eq!(removed_line.len(), 1, "{old_def}: {found:?}");
        let (_, class, missing) = removed_line[0];
        assert_eq!(*class, ExposureClass::WeaklyExposed, "{old_def}: {missing}");
        assert!(
            missing.contains("the class `Row` written inside"),
            "{old_def}: {missing}"
        );
    }
    Ok(())
}

/// Every finding of a check of `files` under `diff`: the probe's expression,
/// its class and what it says is missing.
fn check(
    files: &[(&str, &str)],
    diff: &str,
) -> Result<Vec<(String, ExposureClass, String)>, String> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let project = Project(std::env::temp_dir().join(format!(
        "ripr-py-local-class-removed-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &project.0;
    for (path, text) in files {
        let file = root.join(path);
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        std::fs::write(&file, text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let patch = root.join("change.diff");
    std::fs::write(&patch, diff).map_err(|error| error.to_string())?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(patch),
            ..CheckInput::default()
        },
        &config,
    )?;
    Ok(report
        .findings
        .iter()
        .map(|finding| {
            (
                finding.probe.expression.clone(),
                finding.class.clone(),
                finding.missing.join(" "),
            )
        })
        .collect())
}
