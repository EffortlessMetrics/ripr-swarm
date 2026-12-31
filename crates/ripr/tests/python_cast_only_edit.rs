//! Public-API cases for an edit to a `typing.cast` (#21934): an edit that only
//! adds, drops or retypes the call is not a finding, and any other edit keeps
//! its own.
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
            "ripr-python-cast-only-{}-{}",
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

const CAST: &str = "from typing import cast\n";

/// How many findings `lib.py` gets when `old` becomes `new` in the body of
/// `f(a, b)`, between `head` and `tail`.
fn findings(head: &str, old: &str, new: &str, tail: &str) -> Result<usize, String> {
    let head = format!("{head}\n\ndef f(a, b):\n");
    // A diff shows the lines both versions start with once.
    let kept: usize = old
        .split_inclusive('\n')
        .zip(new.split_inclusive('\n'))
        .take_while(|(old, new)| old == new)
        .map(|(line, _)| line.len())
        .sum();
    let ((same, old), (_, new)) = (old.split_at(kept), new.split_at(kept));
    findings_between(&[(&head, &head), (same, same), (old, new), (tail, tail)])
}

/// How many findings `lib.py` gets when each part goes from its first text to
/// its second.
fn findings_between(parts: &[(&str, &str)]) -> Result<usize, String> {
    let scratch = Scratch::create()?;
    let old: String = parts.iter().map(|(old, _)| *old).collect();
    let new: String = parts.iter().map(|(_, new)| *new).collect();
    scratch.write("lib.py", &new)?;
    scratch.write(
        "tests/test_lib.py",
        "from lib import f\n\n\ndef test_f():\n    assert f(1, 2) == 3\n",
    )?;
    let side = |mark: char, text: &str| -> String {
        text.lines().map(|line| format!("{mark}{line}\n")).collect()
    };
    let body: String = parts
        .iter()
        .map(|(old, new)| {
            if old == new {
                side(' ', old)
            } else {
                side('-', old) + &side('+', new)
            }
        })
        .collect();
    let diff = format!(
        "diff --git a/lib.py b/lib.py\n--- a/lib.py\n+++ b/lib.py\n@@ -1,{} +1,{} @@\n{body}",
        old.lines().count(),
        new.lines().count(),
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
    Ok(findings.len())
}

#[test]
fn an_edit_to_the_cast_alone_is_not_a_finding() -> Result<(), String> {
    let plain = "    return a + b\n";
    let many = "    return cast(\n        int,\n        a + b,\n    )\n";
    for (head, old, new, tail) in [
        (CAST, plain, "    return cast(int, a + b)\n", ""),
        (CAST, "    return cast(int, a + b)\n", plain, ""),
        (
            CAST,
            "    return cast(int, a + b)\n",
            "    return cast(float, a + b)\n",
            "",
        ),
        (CAST, plain, "    return cast(\"Missing\", a + b)\n", ""),
        (
            CAST,
            plain,
            "    return cast(list[\"Missing\"], a + b)\n",
            "",
        ),
        (CAST, plain, "    return cast(int, a) + b\n", ""),
        (CAST, plain, many, ""),
        (CAST, many, plain, ""),
        (
            CAST,
            "    return (a + b) * 1\n",
            "    return cast(int, a + b) * 1\n",
            "",
        ),
        (
            "import typing as t\n",
            plain,
            "    return t.cast(int, a + b)\n",
            "",
        ),
        (
            "from typing import cast as c\n",
            plain,
            "    return c(int, a + b)\n",
            "",
        ),
        (
            CAST,
            "    if a > 0:\n",
            "    if cast(bool, a > 0):\n",
            "        return a + b\n    return 0\n",
        ),
        (
            CAST,
            "    c = a + b\n",
            "    c = a + b\n    cast(int, c)\n",
            "    return c\n",
        ),
        (
            CAST,
            "    c = a + b\n    cast(int, c)\n",
            "    c = a + b\n",
            "    return c\n",
        ),
    ] {
        let found = findings(head, old, new, tail)?;
        if found != 0 {
            return Err(format!("{old:?} -> {new:?}: {found} findings"));
        }
    }
    Ok(())
}

#[test]
fn a_cast_dropped_with_its_import_is_not_a_finding() -> Result<(), String> {
    let found = findings_between(&[
        (CAST, ""),
        ("\n\ndef f(a, b):\n", "\n\ndef f(a, b):\n"),
        ("    return cast(int, a + b)\n", "    return a + b\n"),
    ])?;
    if found == 0 {
        Ok(())
    } else {
        Err(format!("{found} findings"))
    }
}

#[test]
fn an_edit_that_may_do_more_than_the_cast_keeps_its_finding() -> Result<(), String> {
    let plain = "    return a + b\n";
    let cast = "    return cast(int, a + b)\n";
    let guarded =
        "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from typing import cast\n";
    let guarded_type = "from typing import TYPE_CHECKING, cast\n\nif TYPE_CHECKING:\n    from decimal import Decimal\n";
    for (head, old, new) in [
        (CAST, cast, "    return cast(int, a - b)\n"),
        (CAST, plain, "    return cast(int, a - b)\n"),
        // The project's own `cast`, and one that no import binds at run time.
        (
            "def cast(kind, value):\n    return kind(value) + 1\n",
            plain,
            cast,
        ),
        (guarded, plain, cast),
        // The type is evaluated: a name that is not there raises.
        (CAST, plain, "    return cast(Missing, a + b)\n"),
        (guarded_type, plain, "    return cast(Decimal, a + b)\n"),
        (CAST, plain, "    return cast(int[str], a + b)\n"),
        (CAST, plain, "    return cast(int | \"Late\", a + b)\n"),
        // A member, a subscript or a union that the type may not support.
        (
            "import decimal as d\nfrom typing import cast\n",
            plain,
            "    return cast(d.Missing, a + b)\n",
        ),
        (
            "import decimal as d\nfrom typing import cast\n",
            "    return cast(d.Missing, a + b)\n",
            plain,
        ),
        (
            "import decimal as d\nfrom typing import cast\n",
            plain,
            "    return cast(d | None, a + b)\n",
        ),
        (
            "from typing import cast\n\n\nclass Box:\n    pass\n",
            plain,
            "    return cast(Box[int], a + b)\n",
        ),
        (
            "from typing import cast\n\nT = int\ndel T\n",
            plain,
            "    return cast(T, a + b)\n",
        ),
        // Something else holds the name.
        ("from .typing import cast\n", plain, cast),
        (
            "from typing import cast\nfrom helpers import *\n",
            plain,
            cast,
        ),
        (
            "from typing import cast\n\nkeep = lambda cast: cast\n",
            plain,
            cast,
        ),
        ("from typing import cast\n\ncast = max\n", plain, cast),
        // The operands group in another way.
        (
            CAST,
            "    return (a + b) * 2\n",
            "    return cast(int, a) + b * 2\n",
        ),
        (
            CAST,
            "    return cast(int, (a + b)) * 2\n",
            "    return a + b * 2\n",
        ),
        (
            CAST,
            "    return (a + b,)\n",
            "    return cast(tuple, a + b)\n",
        ),
    ] {
        if findings(head, old, new, "")? == 0 {
            return Err(format!("{head:?}: {old:?} -> {new:?} lost its finding"));
        }
    }
    Ok(())
}

#[test]
fn a_cast_in_a_class_body_runs_before_the_names_below_it() -> Result<(), String> {
    let head = "from typing import cast\n\n\nclass Rates:\n";
    let method = "    def rate(self, x):\n";
    let body = "        return x\n";
    let tail = "\n\nclass Late:\n    pass\n\n\ndef f(a, b):\n    return a + b\n";
    for (before, old, new, after, quiet) in [
        (
            "",
            "    rate = 1\n",
            "    rate = cast(Late, 1)\n",
            "",
            false,
        ),
        ("", "    rate = 1\n", "    rate = cast(int, 1)\n", "", true),
        // A default runs with the class body, the body of a method does not.
        (
            "",
            "    def rate(self, x=1):\n",
            "    def rate(self, x=cast(Late, 1)):\n",
            body,
            false,
        ),
        (
            "",
            "    def rate(self, x=1):\n",
            "    def rate(self, x=cast(int, 1)):\n",
            body,
            true,
        ),
        (method, body, "        return cast(Late, x)\n", "", true),
    ] {
        let same = [head, before, after, tail].map(|text| (text, text));
        let [head, before, after, tail] = same;
        let found = findings_between(&[head, before, (old, new), after, tail])?;
        if (found == 0) != quiet {
            return Err(format!("{old:?} -> {new:?}: {found} findings"));
        }
    }
    Ok(())
}
