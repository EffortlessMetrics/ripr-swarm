//! An exact pin on a wrapper's result and a changed helper line the pinned
//! call may not run (#23587; RIPR-SPEC-0159 free-call entry pin).
//!
//! `double` forwards to `helper`, and `assert_eq!(double(4), 4)` returns
//! through `helper`'s guard, so it passes before and after an edit past the
//! guard. Each case writes a small crate, changes one helper line and reads
//! the return-value finding through `check_workspace`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-chain-entry-reach-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(path.join("tests")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"pr\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const ENTRY: &str = "pub fn double(x: u64) -> u64 {\n    helper(x)\n}\n";

/// The class of the return-value finding when `src/lib.rs` is `lib` with the
/// line `was` turned into `now`, under one test holding `body`.
fn class_after(lib: &str, (was, now): (&str, &str), body: &str) -> Result<String, String> {
    let changed = lib
        .lines()
        .position(|line| line == was)
        .ok_or_else(|| format!("premise: `{was}` is a line of {lib}"))?;
    let after = lib.replacen(was, now, 1);
    let tests = format!("use pr::*;\n\n#[test]\nfn pins() {{\n    {body}\n}}\n");
    let scratch = Scratch::create()?;
    let line = changed + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{was}\n+{now}\n"
    );
    for (path, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", after.as_str()),
        ("tests/api.rs", tests.as_str()),
        ("change.diff", diff.as_str()),
    ] {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "return_value")
        .and_then(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no return_value finding: {json}"))
}

fn assert_class(lib: &str, edit: (&str, &str), body: &str, class: &str) -> Result<(), String> {
    assert_eq!(class_after(lib, edit, body)?, class, "{lib}\n{body}");
    Ok(())
}

fn behind(helper: &str) -> String {
    format!("{ENTRY}\n{helper}")
}

const RETURN_ARM: &str = "fn helper(x: u64) -> u64 {
    if x > 100 {
        return x * 2;
    }
    x
}
";
const RETURN_ARM_EDIT: (&str, &str) = ("        return x * 2;", "        return x * 3;");

const AFTER_GUARD: &str = "fn helper(x: u64) -> u64 {
    if x <= 100 {
        return x;
    }
    x * 2
}
";
const AFTER_GUARD_EDIT: (&str, &str) = ("    x * 2", "    x * 3");

const PIN_BELOW: &str = "assert_eq!(double(4), 4);";

#[test]
fn a_pin_that_leaves_before_the_changed_line_is_not_credited() -> Result<(), String> {
    let saturating = AFTER_GUARD.replace("x * 2", "x.saturating_add(2)");
    let two_hops = format!(
        "pub fn double(x: u64) -> u64 {{\n    mid(x)\n}}\n\nfn mid(x: u64) -> u64 {{\n    helper(x)\n}}\n\n{RETURN_ARM}"
    );
    let cases: [(String, (&str, &str)); 4] = [
        (behind(RETURN_ARM), RETURN_ARM_EDIT),
        (behind(AFTER_GUARD), AFTER_GUARD_EDIT),
        (
            behind(&saturating),
            ("    x.saturating_add(2)", "    x.saturating_add(3)"),
        ),
        (two_hops, RETURN_ARM_EDIT),
    ];
    for (lib, edit) in cases {
        assert_class(&lib, edit, PIN_BELOW, "weakly_exposed")?;
    }
    Ok(())
}

#[test]
fn a_line_not_shown_to_run_is_not_credited() -> Result<(), String> {
    // A condition the literal argument does not decide, a match arm the
    // call may not select, and an early exit through `?`.
    let opaque = "fn helper(x: u64) -> u64 {
    if x.count_ones() > 3 {
        return x;
    }
    x * 2
}
";
    assert_class(
        &behind(opaque),
        AFTER_GUARD_EDIT,
        "assert_eq!(double(15), 15);",
        "weakly_exposed",
    )?;
    let question = "fn helper(x: u64) -> Option<u64> {
    let y = x.checked_sub(10)?;
    Some(y * 2)
}
";
    let lib = format!("pub fn double(x: u64) -> Option<u64> {{\n    helper(x)\n}}\n\n{question}");
    assert_class(
        &lib,
        ("    Some(y * 2)", "    Some(y * 3)"),
        "assert_eq!(double(4), None);",
        "weakly_exposed",
    )
}

#[test]
fn a_transformed_argument_is_not_read() -> Result<(), String> {
    // Known loss: the call does run the line (4 + 200 passes the guard), but
    // only an argument the chain hands on unchanged is read.
    let lib = format!("pub fn double(x: u64) -> u64 {{\n    helper(x + 200)\n}}\n\n{AFTER_GUARD}");
    assert_ne!(
        class_after(&lib, AFTER_GUARD_EDIT, "assert_eq!(double(4), 408);")?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_pin_whose_argument_runs_the_changed_line_stays_credited() -> Result<(), String> {
    assert_class(
        &behind(AFTER_GUARD),
        AFTER_GUARD_EDIT,
        "assert_eq!(double(200), 400);",
        "exposed",
    )?;
    assert_class(
        &behind(RETURN_ARM),
        RETURN_ARM_EDIT,
        "assert_eq!(double(200), 400);",
        "exposed",
    )?;
    let two_hops = format!(
        "pub fn double(x: u64) -> u64 {{\n    mid(x)\n}}\n\nfn mid(x: u64) -> u64 {{\n    helper(x)\n}}\n\n{AFTER_GUARD}"
    );
    assert_class(
        &two_hops,
        AFTER_GUARD_EDIT,
        "assert_eq!(double(200), 400);",
        "exposed",
    )?;
    // A guard the call does not take.
    let zero_guard = "fn helper(x: u64) -> u64 {
    if x == 0 {
        return 0;
    }
    x * 2
}
";
    assert_class(
        &behind(zero_guard),
        AFTER_GUARD_EDIT,
        "assert_eq!(double(4), 8);",
        "exposed",
    )
}

#[test]
fn a_line_every_call_runs_stays_credited() -> Result<(), String> {
    let plain = "fn helper(x: u64) -> u64 {\n    x * 2\n}\n";
    let pin = "assert_eq!(double(4), 8);";
    assert_class(&behind(plain), AFTER_GUARD_EDIT, pin, "exposed")?;
    let two_hops = format!(
        "pub fn double(x: u64) -> u64 {{\n    mid(x)\n}}\n\nfn mid(x: u64) -> u64 {{\n    helper(x)\n}}\n\n{plain}"
    );
    assert_class(&two_hops, AFTER_GUARD_EDIT, pin, "exposed")?;
    let lets = "fn helper(x: u64) -> u64 {
    let twice = x + x;
    let base = twice.min(1000);
    base * 2
}
";
    assert_class(
        &behind(lets),
        ("    base * 2", "    base * 3"),
        "assert_eq!(double(4), 16);",
        "exposed",
    )?;
    let after_statements = "fn helper(x: u64) -> u64 {
    let mut total = 0;
    for step in 0..x {
        total += step;
    }
    total + 1
}
";
    assert_class(
        &behind(after_statements),
        ("    total + 1", "    total + 2"),
        "assert_eq!(double(4), 7);",
        "exposed",
    )
}

#[test]
fn a_filled_result_past_an_empty_exit_stays_credited() -> Result<(), String> {
    let question = "fn helper(x: u64) -> Option<u64> {
    let y = x.checked_sub(1)?;
    Some(y * 2)
}
";
    let lib = format!("pub fn double(x: u64) -> Option<u64> {{\n    helper(x)\n}}\n\n{question}");
    assert_class(
        &lib,
        ("    Some(y * 2)", "    Some(y * 3)"),
        "assert_eq!(double(4), Some(6));",
        "exposed",
    )
}

const HELPER_GUARD: &str = "fn inv(x: u64) -> u64 {
    100 - x
}

fn helper(x: u64) -> u64 {
    if inv(x) > 50 {
        x * 2
    } else {
        0
    }
}
";
const HELPER_GUARD_EDIT: (&str, &str) = ("        x * 2", "        x * 3");

#[test]
fn a_pinned_value_no_other_exit_returns_shows_the_line_ran() -> Result<(), String> {
    // The guard is not decided from the literal, but the other branch
    // returns 0, so a pin of 20 ran the changed line.
    assert_class(
        &behind(HELPER_GUARD),
        HELPER_GUARD_EDIT,
        "assert_eq!(double(10), 20);",
        "exposed",
    )?;
    // A pin of 0 is the other branch's value.
    assert_class(
        &behind(HELPER_GUARD),
        HELPER_GUARD_EDIT,
        "assert_eq!(double(80), 0);",
        "weakly_exposed",
    )?;
    // The entry shifts the result, so the pinned 1 is the other branch's 0.
    let shifted = behind(HELPER_GUARD).replacen("    helper(x)\n", "    helper(x) + 1\n", 1);
    assert_class(
        &shifted,
        HELPER_GUARD_EDIT,
        "assert_eq!(double(80), 1);",
        "weakly_exposed",
    )
}

#[test]
fn a_macro_before_the_changed_line_counts_only_when_it_cannot_leave() -> Result<(), String> {
    let helper = |first: &str| {
        behind(&format!(
            "fn helper(x: u64) -> u64 {{\n    {first}\n    x * 2\n}}\n"
        ))
    };
    assert_class(
        &helper("log::debug!(\"{x}\");"),
        AFTER_GUARD_EDIT,
        "assert_eq!(double(4), 8);",
        "exposed",
    )?;
    assert_class(
        &helper("bail!(x);"),
        AFTER_GUARD_EDIT,
        "assert_eq!(double(4), 8);",
        "weakly_exposed",
    )
}

#[test]
fn a_short_circuited_operand_counts_only_when_the_call_runs_it() -> Result<(), String> {
    let lib = "pub fn double(a: bool, x: u64) -> bool {
    helper(a, x)
}

fn helper(a: bool, x: u64) -> bool {
    a && x.is_power_of_two()
}
";
    let edit = (
        "    a && x.is_power_of_two()",
        "    a && x.is_multiple_of(2)",
    );
    assert_class(
        lib,
        edit,
        "assert_eq!(double(false, 4), false);",
        "weakly_exposed",
    )?;
    assert_class(lib, edit, "assert_eq!(double(true, 4), true);", "exposed")
}

/// `double` forwarding to `helper`, both returning `ty`, beside `items`.
fn typed(ty: &str, items: &str, body: &str) -> String {
    format!(
        "{items}pub fn double(x: u64) -> {ty} {{\n    helper(x)\n}}\n\nfn helper(x: u64) -> {ty} {{\n{body}}}\n"
    )
}

const TAIL_EDIT: (&str, &str) = ("    x * 2", "    x * 3");
const ARGUMENT_EDIT: (&str, &str) = ("        x * 2,", "        x * 3,");
const HELPERS: &str = "fn add(a: u64, b: u64) -> u64 {
    a + b
}

fn check(_b: bool) -> u64 {
    0
}

fn need(x: u64) -> Option<u64> {
    if x < 10 {
        return None;
    }
    Some(x)
}

";

#[test]
fn an_exit_earlier_in_the_same_expression_is_not_passed() -> Result<(), String> {
    let none = "assert_eq!(double(4), None);";
    let four = "assert_eq!(double(4), 4);";
    let one_line = [
        "Some(x.checked_sub(10)?.wrapping_add(x * 2))",
        "Some(x.checked_sub(10)? + x * 2)",
    ];
    for line in one_line {
        let lib = typed("Option<u64>", "", &format!("    {line}\n"));
        let was = format!("    {line}");
        let now = was.replace("x * 2", "x * 3");
        assert_class(&lib, (&was, &now), none, "weakly_exposed")?;
    }
    let wrapped = typed(
        "Option<u64>",
        "",
        "    Some(x.checked_sub(10)?.wrapping_add(\n        x * 2,\n    ))\n",
    );
    assert_class(&wrapped, ARGUMENT_EDIT, none, "weakly_exposed")?;
    let second_line = [
        (
            "    Some(x.checked_sub(10)?\n        .saturating_add(x * 2))\n",
            "        .saturating_add(x * 2))",
        ),
        ("    Some(need(x)?\n        + x * 2)\n", "        + x * 2)"),
    ];
    for (body, was) in second_line {
        let now = was.replace("x * 2", "x * 3");
        assert_class(
            &typed("Option<u64>", HELPERS, body),
            (was, &now),
            none,
            "weakly_exposed",
        )?;
    }
    let argument = typed(
        "Option<u64>",
        HELPERS,
        "    Some(add(\n        need(x)?,\n        x * 2,\n    ))\n",
    );
    assert_class(&argument, ARGUMENT_EDIT, none, "weakly_exposed")?;
    for first in [
        "match x {\n            4 => return 4,\n            v => v,\n        }",
        "if x < 10 { return x } else { x }",
        "check(x > 10 || return x)",
    ] {
        let body = format!("    add(\n        {first},\n        x * 2,\n    )\n");
        assert_class(
            &typed("u64", HELPERS, &body),
            ARGUMENT_EDIT,
            four,
            "weakly_exposed",
        )?;
    }
    // A filled result shows that the `?` before the line did not leave.
    let lib = typed("Option<u64>", "", "    Some(x.checked_sub(10)? + x * 2)\n");
    assert_class(
        &lib,
        (
            "    Some(x.checked_sub(10)? + x * 2)",
            "    Some(x.checked_sub(10)? + x * 3)",
        ),
        "assert_eq!(double(20), Some(70));",
        "exposed",
    )
}

#[test]
fn a_labeled_break_past_the_line_is_an_exit() -> Result<(), String> {
    let value = typed(
        "u64",
        "",
        "    'a: {\n        if x == 0 {\n            return 0;\n        }\n        if x < 100 {\n            break 'a x;\n        }\n        x * 2\n    }\n",
    );
    assert_class(
        &value,
        ("        x * 2", "        x * 3"),
        "assert_eq!(double(4), 4);",
        "weakly_exposed",
    )?;
    let option = "    'a: {\n        if x < 10 {\n            break 'a None;\n        }\n        Some(x * 2)\n    }\n";
    let bound = "    let y = 'a: {\n        if x < 10 {\n            break 'a None;\n        }\n        Some(x * 2)\n    };\n    y\n";
    let edit = ("        Some(x * 2)", "        Some(x * 3)");
    for body in [option, bound] {
        let lib = typed("Option<u64>", "", body);
        assert_class(&lib, edit, "assert_eq!(double(4), None);", "weakly_exposed")?;
        // The `break` is not taken, so the call runs the line.
        assert_class(&lib, edit, "assert_eq!(double(20), Some(60));", "exposed")?;
    }
    Ok(())
}

#[test]
fn a_local_macro_under_a_standard_name_may_leave() -> Result<(), String> {
    let debug = "macro_rules! debug {
    ($x:ident) => {
        if $x < 10 {
            return $x;
        }
    };
}

";
    for (name, items) in [
        ("debug", debug.to_string()),
        ("println", debug.replace("debug", "println")),
    ] {
        let body = format!("    {name}!(x);\n    x * 2\n");
        assert_class(
            &typed("u64", &items, &body),
            TAIL_EDIT,
            "assert_eq!(double(4), 4);",
            "weakly_exposed",
        )?;
    }
    Ok(())
}

#[test]
fn an_attribute_around_the_changed_line_is_not_read() -> Result<(), String> {
    let lib = typed(
        "u64",
        "",
        "    #[cfg(any())]\n    {\n        return x * 2;\n    }\n    x\n",
    );
    assert_class(
        &lib,
        ("        return x * 2;", "        return x * 3;"),
        "assert_eq!(double(4), 4);",
        "weakly_exposed",
    )
}

#[test]
fn a_guard_against_a_literal_name_is_read() -> Result<(), String> {
    let guard = "    if x > MAX {\n        return MAX;\n    }\n    x * 2\n";
    let constant = typed("u64", "const MAX: u64 = 100;\n\n", guard);
    let local = typed(
        "u64",
        "",
        "    let limit = 100;\n    if x > limit {\n        return limit;\n    }\n    x * 2\n",
    );
    for lib in [&constant, &local] {
        assert_class(lib, TAIL_EDIT, "assert_eq!(double(4), 8);", "exposed")?;
        assert_class(
            lib,
            TAIL_EDIT,
            "assert_eq!(double(200), 100);",
            "weakly_exposed",
        )?;
    }
    // A computed, mutable or shadowed name is no literal.
    for body in [
        "    let limit = x * 1000;\n    if x > limit {\n        return 0;\n    }\n    x * 2\n",
        "    let mut limit = 100;\n    limit = 0;\n    if x > limit {\n        return 0;\n    }\n    x * 2\n",
        "    let limit = 100;\n    let limit = limit - 100;\n    if x > limit {\n        return 0;\n    }\n    x * 2\n",
    ] {
        assert_class(
            &typed("u64", "", body),
            TAIL_EDIT,
            "assert_eq!(double(4), 0);",
            "weakly_exposed",
        )?;
    }
    let shadowed = typed(
        "u64",
        "const MAX: u64 = 100;\n\n",
        "    let MAX = 0;\n    if x > MAX {\n        return 0;\n    }\n    x * 2\n",
    );
    assert_class(
        &shadowed,
        TAIL_EDIT,
        "assert_eq!(double(4), 0);",
        "weakly_exposed",
    )
}
