//! Public-API cases for a Python predicate on a local derived from one
//! parameter (#17746).
//!
//! The owner compares a local, `if n == 1:`, and the edit adds `and not gnu`.
//! When the local's one binding is the parameter itself or the parameter
//! under `abs`, `float` and `int`, a test's literal argument places the
//! local, so an exact assertion on the boundary input reads `exposed`. Any
//! derivation whose value is not certain from the literal, or any binding
//! that may not run, leaves the operand unread and the finding must not read
//! `exposed`.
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
            "ripr-python-derived-numeric-local-{}-{}",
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

const HEADER: &str = "def size(value, gnu=False):";
const ON_BOUNDARY: &str = "assert size(1, gnu=True) == \"1B\"";

/// The classification of the one finding, and whether a test call was read
/// as placing `n` on the boundary, for the `if n == 1:` to
/// `if n == 1 and not gnu:` edit of an owner that starts with `header`,
/// runs `setup` lines before the guard, and is called by a test whose body
/// is `test`.
fn verdict(header: &str, setup: &[&str], test: &str) -> Result<(String, bool), String> {
    verdict_at("1", header, setup, test)
}

/// [`verdict`] for a guard that compares `n` with `boundary` instead of `1`.
fn verdict_at(
    boundary: &str,
    header: &str,
    setup: &[&str],
    test: &str,
) -> Result<(String, bool), String> {
    let setup: String = setup.iter().map(|line| format!("    {line}\n")).collect();
    let before = &format!("    if n == {boundary}:");
    let after = &format!("    if n == {boundary} and not gnu:");
    let owner = format!(
        "{header}\n{setup}{after}\n        return \"1 Byte\"\n    return f\"{{int(n)}}B\"\n"
    );
    let line = owner
        .lines()
        .position(|text| text == after.as_str())
        .map(|at| at + 1)
        .ok_or("the owner must hold the changed line")?;
    let diff = format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -{line},1 +{line},1 @@\n-{before}\n+{after}\n"
    );
    let scratch = Scratch::create()?;
    scratch.write("size.py", &owner)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write(
        "tests/test_size.py",
        &format!("from size import size\n\n\ndef test_size_gnu_one():\n    {test}\n"),
    )?;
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
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding: {json}"));
    };
    if finding["canonical_gap"]["normalized_discriminator"]
        != format!("n=={boundary}_and_not_gnu").as_str()
    {
        return Err(format!("the finding must be the changed guard: {finding}"));
    }
    let placed = finding["activation"]["observed_values"]
        .as_array()
        .is_some_and(|values| {
            values
                .iter()
                .any(|value| value["value"] == format!("n == {boundary}").as_str())
        });
    Ok((
        finding["classification"].as_str().unwrap_or("").to_string(),
        placed,
    ))
}

#[test]
fn a_literal_argument_places_a_local_derived_from_the_parameter() -> Result<(), String> {
    let cases: [(&str, &[&str], &str); 9] = [
        ("abs over float", &["n = abs(float(value))"], ON_BOUNDARY),
        ("the bare parameter", &["n = value"], ON_BOUNDARY),
        (
            "an annotated binding",
            &["n: float = float(value)"],
            ON_BOUNDARY,
        ),
        (
            "abs of a negative literal",
            &["n = abs(value)"],
            "assert size(-1, gnu=True) == \"1B\"",
        ),
        (
            "float of a float literal",
            &["n = float(value)"],
            "assert size(1.0, gnu=True) == \"1B\"",
        ),
        (
            "a keyword argument",
            &["n = abs(float(value))"],
            "assert size(value=1, gnu=True) == \"1B\"",
        ),
        (
            "a condition header continued over lines binds nothing",
            &["n = abs(float(value))", "if (", "    gnu", "):", "    pass"],
            ON_BOUNDARY,
        ),
        (
            "a one-line branch that binds another name",
            &["n = abs(float(value))", "if gnu: m = 0"],
            ON_BOUNDARY,
        ),
        (
            "an import that binds another name",
            &["n = value", "from math import pi as m"],
            ON_BOUNDARY,
        ),
    ];
    for (name, setup, test) in cases {
        assert_eq!(
            verdict(HEADER, setup, test)?,
            ("exposed".to_string(), true),
            "{name}"
        );
    }
    Ok(())
}

/// Cases whose local no call places by its text, but whose assertion holds on
/// the new guard only. Running both versions reads that (#21049).
const STATES_ONE_VERSION: [&str; 7] = [
    "a binding inside a loop",
    "a one-line while rebinding",
    "a two-argument call",
    "an augmented rebinding",
    "the parameter rebound first",
    "int of a float literal",
    "float of a string literal",
];

#[test]
fn an_uncertain_derivation_or_an_off_boundary_input_is_not_placed() -> Result<(), String> {
    let cases: [(&str, &str, &[&str], &str); 27] = [
        (
            "the input is off the boundary",
            HEADER,
            &["n = abs(float(value))"],
            "assert size(2, gnu=True) == \"2B\"",
        ),
        (
            "arithmetic on the parameter",
            HEADER,
            &["n = value * 2"],
            ON_BOUNDARY,
        ),
        (
            "a two-argument call",
            HEADER,
            &["n = round(value, 0)"],
            ON_BOUNDARY,
        ),
        (
            "a second binding in a branch",
            HEADER,
            &["n = 0", "if not gnu:", "    n = value"],
            ON_BOUNDARY,
        ),
        // Review on #18214: a one-line suite after a condition header is a
        // statement that rebinds the local.
        (
            "a one-line if rebinding",
            HEADER,
            &["n = abs(float(value))", "if gnu: n = 0"],
            ON_BOUNDARY,
        ),
        // Fourth review on #18214: rebindings a line-by-line reader misses.
        (
            "a backslash-continued target list",
            HEADER,
            &["n = abs(float(value))", "n, \\", "    m = 0, 0"],
            "assert size(1, gnu=True) == \"0B\"",
        ),
        (
            "a for target split over two lines",
            HEADER,
            &[
                "n = abs(float(value))",
                "for (m,",
                "     n) in [(0, 0)]: pass",
            ],
            "assert size(1, gnu=True) == \"0B\"",
        ),
        (
            "a match capture pattern",
            HEADER,
            &["n = abs(float(value))", "match [0]:", "    case [n]: pass"],
            "assert size(1, gnu=True) == \"0B\"",
        ),
        (
            "a backslash-continued import",
            HEADER,
            &["n = value", "from math import e, \\", "    pi as n"],
            "assert size(1, gnu=True) == \"3B\"",
        ),
        (
            "a builtin replaced through the builtins module",
            HEADER,
            &[
                "import builtins",
                "builtins.abs = lambda x: 0",
                "n = abs(value)",
            ],
            "assert size(1, gnu=True) == \"0B\"",
        ),
        (
            "a match statement that binds another name",
            HEADER,
            &["n = abs(float(value))", "match [0]:", "    case [m]: pass"],
            ON_BOUNDARY,
        ),
        // Automated review on #18214: the selected line sits in a docstring
        // and the real assignment is continued over two lines.
        (
            "a docstring line that reads like the binding",
            HEADER,
            &["\"\"\"", "n = value", "\"\"\"", "n \\", "    = value * 2"],
            "assert size(1, gnu=True) == \"2B\"",
        ),
        (
            "a builtin rebound as a destructured for target",
            HEADER,
            &["for (abs,) in [(lambda x: 0,)]: pass", "n = abs(value)"],
            "assert size(1, gnu=True) == \"0B\"",
        ),
        (
            "an off-boundary input under a header continued over lines",
            HEADER,
            &["n = abs(float(value))", "if (", "    gnu", "):", "    pass"],
            "assert size(2, gnu=True) == \"2B\"",
        ),
        (
            "a one-line while rebinding",
            HEADER,
            &["n = abs(float(value))", "while n > 5: n = n - 1"],
            ON_BOUNDARY,
        ),
        // Review on #18214: an import rebinds the local like an assignment.
        (
            "a from-import alias rebinding",
            HEADER,
            &["n = value", "from math import pi as n"],
            ON_BOUNDARY,
        ),
        (
            "an import alias rebinding",
            HEADER,
            &["n = value", "import math as n"],
            ON_BOUNDARY,
        ),
        (
            "a one-line if import rebinding",
            HEADER,
            &["n = value", "if gnu: from math import pi as n"],
            ON_BOUNDARY,
        ),
        (
            "a parenthesized from-import rebinding",
            HEADER,
            &["n = value", "from math import (e, pi as n)"],
            ON_BOUNDARY,
        ),
        (
            "a binding inside a loop",
            HEADER,
            &["for _ in range(2):", "    n = value"],
            ON_BOUNDARY,
        ),
        (
            "an augmented rebinding",
            HEADER,
            &["n = abs(value)", "n += 1"],
            "assert size(0, gnu=True) == \"1B\"",
        ),
        (
            "the parameter rebound first",
            HEADER,
            &["value = value + 1", "n = abs(value)"],
            "assert size(0, gnu=True) == \"1B\"",
        ),
        (
            "a module function named abs",
            "def abs(x):\n    return 7\n\n\ndef size(value, gnu=False):",
            &["n = abs(value)"],
            ON_BOUNDARY,
        ),
        (
            "an import named abs",
            "from math import fabs as abs\n\n\ndef size(value, gnu=False):",
            &["n = abs(value)"],
            ON_BOUNDARY,
        ),
        (
            "int of a float literal",
            HEADER,
            &["n = int(value)"],
            "assert size(1.5, gnu=True) == \"1B\"",
        ),
        (
            "float of a string literal",
            HEADER,
            &["n = float(value)"],
            "assert size(\"1\", gnu=True) == \"1B\"",
        ),
        (
            "a truthiness assertion",
            HEADER,
            &["n = abs(float(value))"],
            "assert size(1, gnu=True)",
        ),
    ];
    for (name, header, setup, test) in cases {
        let (classification, placed) = verdict(header, setup, test)?;
        let credited = STATES_ONE_VERSION.contains(&name);
        assert_eq!(classification == "exposed", credited, "{name}");
        assert!(!placed, "{name}");
    }
    Ok(())
}

/// Review on #18214: `float` rounds an integer that binary64 cannot hold, so
/// `int(float(9007199254740993))` is `9007199254740992` and a test passing
/// the odd literal never places the local on a guard that names it. The
/// test passes on the old and the new owner alike.
#[test]
fn an_integer_that_float_rounds_does_not_place_the_local() -> Result<(), String> {
    const ROUNDED: &str = "9007199254740993";
    const HELD: &str = "9007199254740992";
    let setup: &[&str] = &["n = int(float(value))"];
    let call =
        |literal: &str, result: &str| format!("assert size({literal}, gnu=True) == \"{result}B\"");
    for (name, boundary, literal) in [
        ("a small exact integer", "7", "7"),
        ("the largest run of exact integers", HELD, HELD),
    ] {
        assert_eq!(
            verdict_at(boundary, HEADER, setup, &call(literal, literal))?,
            ("exposed".to_string(), true),
            "{name}"
        );
    }
    // Python returns the rounded value, so this assertion holds at runtime.
    let (class, placed) = verdict_at(ROUNDED, HEADER, setup, &call(ROUNDED, HELD))?;
    assert!(
        class != "exposed" && !placed,
        "a rounded integer must stay unplaced: {class} {placed}"
    );
    // Without `float` the same literal is exact and places the local.
    assert_eq!(
        verdict_at(
            ROUNDED,
            HEADER,
            &["n = int(value)"],
            &call(ROUNDED, ROUNDED)
        )?,
        ("exposed".to_string(), true)
    );
    Ok(())
}
