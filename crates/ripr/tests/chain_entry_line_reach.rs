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
        ("src/big.rs", BIG_FILE),
        (
            "src/log.rs",
            if lib.contains("mod log;") || lib.contains("mod r#log;") {
                LOG_FILE
            } else {
                ""
            },
        ),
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
        "    let limit = x / 2;\n    if x > limit {\n        return 0;\n    }\n    x * 2\n",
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
    // An inner `const` of the name is the one the guard reads.
    let shadowed = typed(
        "u64",
        "const MAX: u64 = 100;\n\n",
        "    const MAX: u64 = 1;\n    if x > MAX {\n        return 4;\n    }\n    x * 2\n",
    );
    assert_class(
        &shadowed,
        TAIL_EDIT,
        "assert_eq!(double(4), 4);",
        "weakly_exposed",
    )
}

/// A guard on `LIMIT`, which the module declares as 1, ahead of the changed
/// line.
const LIMIT_GUARD: &str = "    if x > LIMIT {\n        return x * 2;\n    }\n    x\n";
const LIMIT_EDIT: (&str, &str) = ("        return x * 2;", "        return x * 3;");
/// `src/big.rs` beside every written `src/lib.rs`; only a `mod big;` reads it.
const BIG_FILE: &str = "pub const LIMIT: u64 = 100;\n";
const BIG: &str = "const LIMIT: u64 = 1;\n\nmod big;\n\n";

/// `src/log.rs` beside a `src/lib.rs` that declares `mod log;`: a macro that
/// leaves, exported under the name `debug`.
const LOG_FILE: &str = "macro_rules! leave {\n    ($x:ident) => {\n        if $x < 10 {\n            return $x;\n        }\n    };\n}\npub(crate) use leave as debug;\n";

#[test]
fn a_constant_another_scope_may_redeclare_is_not_read() -> Result<(), String> {
    let pin = "assert_eq!(double(4), 4);";
    let glob = format!("    use big::*;\n{LIMIT_GUARD}");
    let glob_after = LIMIT_GUARD.replace("    x\n", "    use big::*;\n    x\n");
    for body in [glob, glob_after] {
        assert_class(&typed("u64", BIG, &body), LIMIT_EDIT, pin, "weakly_exposed")?;
    }
    // The macro call after the guard declares a `LIMIT` for the whole body.
    let declaring = "const LIMIT: u64 = 1;\n\nmacro_rules! def {\n    ($n:ident) => {\n        const $n: u64 = 100;\n    };\n}\n\n";
    let body = LIMIT_GUARD.replace("    x\n", "    def!(LIMIT);\n    x\n");
    assert_class(
        &typed("u64", declaring, &body),
        LIMIT_EDIT,
        pin,
        "weakly_exposed",
    )?;
    // The owner is an item of `inner`, not of the module that holds `LIMIT`.
    let inner = format!(
        "{BIG}pub use inner::double;\n\nmod inner {{\nuse crate::big::*;\n\n{}}}\n",
        typed("u64", "", LIMIT_GUARD)
    );
    assert_class(&inner, LIMIT_EDIT, pin, "weakly_exposed")
}

#[test]
fn a_brace_in_a_condition_head_does_not_hide_the_branch() -> Result<(), String> {
    let shape = "enum Shape {\n    Circle { radius: u64 },\n    Other,\n}\n\nfn shape(x: u64) -> Shape {\n    if x > 100 {\n        return Shape::Circle { radius: x };\n    }\n    Shape::Other\n}\n\nstruct Cfg {\n    limit: u64,\n}\n\nfn over(c: Cfg) -> bool {\n    c.limit > 100\n}\n\n";
    for head in [
        "if let Shape::Circle { radius: _ } = shape(x)",
        "if let Shape::Circle { .. } = shape(x)",
        "if (0..x).any(|i| { i > 100 })",
        "if x > { 100 }",
        "if match x { 4 => false, _ => true }",
        "if over(Cfg { limit: x })",
    ] {
        let body = format!("    {head} {{\n        return x * 2;\n    }}\n    x\n");
        assert_class(
            &typed("u64", shape, &body),
            LIMIT_EDIT,
            "assert_eq!(double(4), 4);",
            "weakly_exposed",
        )?;
    }
    Ok(())
}

#[test]
fn an_exit_inside_macro_arguments_is_an_exit() -> Result<(), String> {
    let early = "macro_rules! early {\n    ($x:ident) => {\n        if $x < 10 {\n            return None;\n        } else {\n            0\n        }\n    };\n}\n\n";
    for (items, first) in [
        ("", "let v = vec![x.checked_sub(10)?];\n    let _ = v;"),
        ("", "println!(\"{}\", x.checked_sub(10)?);"),
        (early, "let v = vec![early!(x)];\n    let _ = v;"),
    ] {
        let body = format!("    {first}\n    Some(x * 2)\n");
        assert_class(
            &typed("Option<u64>", items, &body),
            ("    Some(x * 2)", "    Some(x * 3)"),
            "assert_eq!(double(4), None);",
            "weakly_exposed",
        )?;
    }
    for first in [
        "let v = vec![match x.checked_sub(10) { None => return 4, Some(v) => v }];\n    let _ = v;",
        "assert_eq!(if x < 10 { return x } else { x }, x);",
        "let _ = matches!(if x < 10 { return x } else { x }, 0);",
        "dbg!(if x < 10 { return x } else { x });",
        "let _ = format!(\"{}\", if x < 10 { return x } else { x });",
        "eprint!(\"{}\", if x < 10 { return x } else { x });",
    ] {
        let body = format!("    {first}\n    x * 2\n");
        assert_class(
            &typed("u64", "", &body),
            TAIL_EDIT,
            "assert_eq!(double(4), 4);",
            "weakly_exposed",
        )?;
    }
    // The pinned 0 is returned from inside `vec!`, not by another exit read.
    let hidden =
        "    let v = vec![if x < 10 { return 0 } else { x }];\n    let _ = v;\n    x * 2\n";
    assert_class(
        &typed("u64", "", hidden),
        TAIL_EDIT,
        "assert_eq!(double(4), 0);",
        "weakly_exposed",
    )?;
    let labeled = "    'a: {\n        let v = vec![if x < 10 { break 'a x } else { x }];\n        let _ = v;\n        x * 2\n    }\n";
    assert_class(
        &typed("u64", "", labeled),
        ("        x * 2", "        x * 3"),
        "assert_eq!(double(4), 4);",
        "weakly_exposed",
    )
}

#[test]
fn a_qualified_macro_the_workspace_rebinds_may_leave() -> Result<(), String> {
    let early = "macro_rules! early {\n    ($x:ident) => {\n        if $x < 10 {\n            return $x;\n        }\n    };\n}\n";
    let module = format!("mod log {{\n{early}pub(crate) use early as debug;\n}}\n\n");
    let alias =
        format!("mod mine {{\n{early}pub(crate) use early as debug;\n}}\nuse mine as log;\n\n");
    let spaced = format!("{}\n", early.replace("early", "debug"));
    for (items, call) in [
        (module, "log::debug!(x);"),
        (alias, "log::debug!(x);"),
        (spaced, "debug ! (x);"),
    ] {
        let body = format!("    {call}\n    x * 2\n");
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
fn a_guard_past_more_shapes_is_read() -> Result<(), String> {
    let literal_guard = "    if x > 100 {\n        return 100;\n    }\n";
    let named_guard = "    if x > MAX {\n        return 100;\n    }\n";
    let tests_mod = "const MAX: u64 = 100;\n\n#[cfg(test)]\nmod tests {\n    use super::MAX;\n\n    #[test]\n    fn t() {\n        assert_eq!(MAX, 100);\n    }\n}\n\n";
    for (items, first, guard) in [
        ("", "    eprint!(\"{x}\");\n", literal_guard),
        ("", "    print!(\"{x}\");\n", literal_guard),
        (
            "",
            "    let mut s = String::new();\n    {\n        use std::fmt::Write;\n        let _ = writeln!(s, \"{x}\");\n    }\n",
            literal_guard,
        ),
        (
            "#[allow(dead_code)]\nconst MAX: u64 = 100;\n\n",
            "",
            named_guard,
        ),
        ("", "    const MAX: u64 = 100;\n", named_guard),
        (tests_mod, "", named_guard),
        ("const MAX: u64 = 0x64;\n\n", "", named_guard),
        ("const MAX: u64 = 0o144;\n\n", "", named_guard),
        (
            "",
            "    let max = 0b110_0100;\n",
            "    if x > max {\n        return 100;\n    }\n",
        ),
    ] {
        let lib = typed("u64", items, &format!("{first}{guard}    x * 2\n"));
        assert_class(&lib, TAIL_EDIT, "assert_eq!(double(4), 8);", "exposed")?;
        assert_class(
            &lib,
            TAIL_EDIT,
            "assert_eq!(double(200), 100);",
            "weakly_exposed",
        )?;
    }
    Ok(())
}

#[test]
fn a_const_generic_of_the_owner_hides_the_module_constant() -> Result<(), String> {
    // `helper` reads its own `LIMIT`, not the module's.
    let helper = "fn helper<const LIMIT: u64>(x: u64) -> u64 {\n    if x > LIMIT {\n        return x * 2;\n    }\n    x\n}\n";
    let direct = format!(
        "const LIMIT: u64 = 1;\n\npub fn double(x: u64) -> u64 {{\n    helper::<100>(x)\n}}\n\n{helper}"
    );
    let two_hops = format!(
        "const LIMIT: u64 = 1;\n\npub fn double(x: u64) -> u64 {{\n    mid::<100>(x)\n}}\n\nfn mid<const N: u64>(x: u64) -> u64 {{\n    helper::<N>(x)\n}}\n\n{helper}"
    );
    for lib in [direct, two_hops] {
        assert_class(
            &lib,
            LIMIT_EDIT,
            "assert_eq!(double(4), 4);",
            "weakly_exposed",
        )?;
    }
    Ok(())
}

#[test]
fn an_import_or_a_macro_name_that_hides_a_local_macro_may_leave() -> Result<(), String> {
    let pin = "assert_eq!(double(4), 4);";
    let call = "    debug!(x);\n    x * 2\n";
    let raw = "macro_rules! r#debug {\n    ($x:ident) => {\n        if $x < 10 {\n            return $x;\n        }\n    };\n}\n\n";
    for items in [
        "mod log;\nuse log::debug;\n\n",
        "mod log;\nuse log::{debug};\n\n",
        raw,
    ] {
        assert_class(&typed("u64", items, call), TAIL_EDIT, pin, "weakly_exposed")?;
    }
    // `std` is the standard library here, so its macro hands control back.
    let std = typed(
        "u64",
        "use std::{self, println};\n\n",
        "    println!(\"{x}\");\n    x * 2\n",
    );
    assert_class(&std, TAIL_EDIT, "assert_eq!(double(4), 8);", "exposed")
}

#[test]
fn a_raw_name_or_a_glob_may_hide_a_local_macro() -> Result<(), String> {
    let pin = "assert_eq!(double(4), 4);";
    let call = "    debug!(x);\n    x * 2\n";
    for items in [
        "mod log;\nuse log::r#debug;\n\n",
        "mod log;\nuse log::debug as r#debug;\n\n",
        "mod log;\nuse log::{r#debug};\n\n",
        "mod r#log;\nuse log::debug;\n\n",
        "mod log;\nuse log::*;\n\n",
        "mod log;\nuse log::*;\n\n#[cfg(test)]\nmod tests {\n    use log::debug;\n}\n\n",
        "mod log;\nuse log::*;\n\n#[cfg(feature = \"nope\")]\nuse log::debug;\n\n",
    ] {
        assert_class(&typed("u64", items, call), TAIL_EDIT, pin, "weakly_exposed")?;
    }
    // The generic parameter is written raw and read bare.
    let generic = "const LIMIT: u64 = 100;\n\npub fn double(x: u64) -> u64 {\n    helper::<1>(x)\n}\n\nfn helper<const r#LIMIT: u64>(x: u64) -> u64 {\n    if x > LIMIT {\n        return x;\n    }\n    x * 2\n}\n";
    assert_class(generic, TAIL_EDIT, pin, "weakly_exposed")
}

#[test]
fn a_binding_outside_the_owner_s_scope_changes_nothing() -> Result<(), String> {
    let call = "    println!(\"{x}\");\n    x * 2\n";
    let pin = "assert_eq!(double(4), 8);";
    for items in [
        "mod a {\n    pub mod std {}\n}\nuse std::println;\n\n",
        "mod a {\n    pub mod std {}\n}\nuse ::std::println;\n\n",
        "mod a {\n    pub fn std() {}\n    pub mod b {\n        pub use super::std;\n    }\n}\nuse std::println;\n\n",
    ] {
        assert_class(&typed("u64", items, call), TAIL_EDIT, pin, "exposed")?;
    }
    // An item macro call in the module declares no crate name by itself.
    let item_macro = "macro_rules! mk {\n    ($name:ident) => {\n        pub struct $name;\n    };\n}\nmk!(Marker);\nuse std::println;\n\n";
    assert_class(&typed("u64", item_macro, call), TAIL_EDIT, pin, "exposed")?;
    // A `use` of the owner's module names the macro, ahead of any glob.
    let named = "mod a {\n    pub fn one() {}\n}\nuse a::*;\nuse std::println;\n\n";
    assert_class(&typed("u64", named, call), TAIL_EDIT, pin, "exposed")?;
    // A nested `fn`'s generic parameter leaves the module constant in scope.
    let nested = "    fn inner<const LIMIT: u64>(v: u64) -> u64 {\n        v\n    }\n    if x > LIMIT {\n        return inner::<1>(x);\n    }\n    x * 2\n";
    assert_class(
        &typed("u64", "const LIMIT: u64 = 100;\n\n", nested),
        TAIL_EDIT,
        pin,
        "exposed",
    )
}

#[test]
fn an_untyped_literal_is_read_only_in_a_type_that_holds_it() -> Result<(), String> {
    // As an `i8`, 255 and 0xFF are -1, so the call returns at the guard.
    for value in ["0xFF", "255"] {
        let lib = format!(
            "#![allow(overflowing_literals)]\n\npub fn double(x: i8) -> i8 {{\n    helper(x)\n}}\n\nfn helper(x: i8) -> i8 {{\n    let l = {value};\n    if x > l {{\n        return x;\n    }}\n    x * 2\n}}\n"
        );
        assert_class(
            &lib,
            TAIL_EDIT,
            "assert_eq!(double(4), 4);",
            "weakly_exposed",
        )?;
    }
    // A literal beside the name does not hide a value the parameter holds.
    let beside = "    let limit = 100;\n    if x > limit && limit > 1 {\n        return limit;\n    }\n    x * 2\n";
    assert_class(
        &typed("u64", "", beside),
        TAIL_EDIT,
        "assert_eq!(double(4), 8);",
        "exposed",
    )?;
    let wide =
        "    let limit = 1000;\n    if x > limit {\n        return limit;\n    }\n    x * 2\n";
    assert_class(
        &typed("u64", "", wide),
        TAIL_EDIT,
        "assert_eq!(double(4), 8);",
        "exposed",
    )
}

#[test]
fn a_guard_the_call_takes_is_read_in_any_radix() -> Result<(), String> {
    let guard = "    if x > MAX {\n        return x * 2;\n    }\n    x\n";
    for value in ["0x64", "0o144", "0b110_0100"] {
        let lib = typed("u64", &format!("const MAX: u64 = {value};\n\n"), guard);
        let edit = ("        return x * 2;", "        return x * 3;");
        assert_class(&lib, edit, "assert_eq!(double(200), 400);", "exposed")?;
        assert_class(&lib, edit, "assert_eq!(double(4), 4);", "weakly_exposed")?;
    }
    Ok(())
}
