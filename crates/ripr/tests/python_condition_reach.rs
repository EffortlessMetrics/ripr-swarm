//! Public-API cases for a changed condition that a related test call never
//! gets to (#20271).
//!
//! Each refusal has a control: the same owner, called with an input that
//! reaches the changed line and gives the two versions different results,
//! stays `exposed`.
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
            "ripr-python-condition-reach-{}-{}",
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

/// One hunk between the common head and tail of the two sources.
fn diff(old: &str, new: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &old[head..old.len() - tail];
    let added = &new[head..new.len() - tail];
    let body: String = removed
        .iter()
        .map(|line| format!("-{line}\n"))
        .chain(added.iter().map(|line| format!("+{line}\n")))
        .collect();
    let start = |count: usize| if count == 0 { head } else { head + 1 };
    format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -{},{} +{},{} @@\n{body}",
        start(removed.len()),
        removed.len(),
        start(added.len()),
        added.len()
    )
}

/// The findings for the edit `old` -> `new` of `size.py` under one test body.
fn findings(old: &str, new: &str, test: &str) -> Result<Vec<Value>, String> {
    let scratch = Scratch::create()?;
    scratch.write("size.py", new)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write("tests/test_size.py", &format!("import pytest\n{test}"))?;
    scratch.write("change.diff", &diff(old, new))?;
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
    json["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| "missing findings".to_string())
}

/// The finding on the changed line holding `text`.
fn finding(old: &str, new: &str, text: &str, test: &str) -> Result<Value, String> {
    let line = new
        .lines()
        .position(|line| line.contains(text))
        .map(|at| at + 1)
        .ok_or("the new source must hold the changed line")?;
    findings(old, new, test)?
        .into_iter()
        .find(|finding| finding["probe"]["line"].as_u64() == Some(line as u64))
        .ok_or_else(|| format!("no finding on line {line}"))
}

fn test_of(lines: &[&str]) -> String {
    let body: String = lines.iter().map(|line| format!("    {line}\n")).collect();
    format!("from size import f\n\n\ndef test_f():\n{body}")
}

/// The finding must not read `exposed`, and must say why the call that
/// matches the bound does not count.
fn refused(old: &str, new: &str, text: &str, test: &[&str], reason: &str) -> Result<(), String> {
    let finding = finding(old, new, text, &test_of(test))?;
    let missing = finding["missing"][0].as_str().unwrap_or("");
    if finding["classification"] != "weakly_exposed" || !missing.contains(reason) {
        return Err(format!("expected a refusal naming `{reason}`: {finding}"));
    }
    Ok(())
}

fn credited(old: &str, new: &str, text: &str, test: &[&str]) -> Result<(), String> {
    let finding = finding(old, new, text, &test_of(test))?;
    if finding["classification"] != "exposed" {
        return Err(format!("expected exposed for {test:?}: {finding}"));
    }
    Ok(())
}

const ARMS: &str = "def f(n):\n    if n > 3:\n        return 'mid'\n    elif n > 5:\n        return 'big'\n    return 'small'\n";

#[test]
fn a_call_an_earlier_arm_takes_is_no_boundary_witness() -> Result<(), String> {
    let new = ARMS.replace("n > 5", "n >= 5");
    refused(
        ARMS,
        &new,
        "elif",
        &["assert f(5) == 'mid'", "assert f(2) == 'small'"],
        "an earlier arm (`n > 3`) takes it",
    )?;
    // The added arm can never run: neither it nor its body is credited.
    let without = ARMS.replace("    elif n > 5:\n        return 'big'\n", "");
    let test = ["assert f(5) == 'mid'", "assert f(6) == 'mid'"];
    refused(&without, ARMS, "elif", &test, "an earlier arm (`n > 3`)")?;
    let body = finding(&without, ARMS, "'big'", &test_of(&test))?;
    if body["classification"] == "exposed" {
        return Err(format!("the arm body never runs: {body}"));
    }
    // Control: the arm is reached and splits the versions.
    let old = ARMS.replace("n > 3", "n > 9");
    let new = old.replace("n > 5", "n >= 5");
    credited(&old, &new, "elif", &["assert f(5) == 'big'"])
}

const EXITS: &str = "def f(value, floor=2, flag=False):\n    if flag:\n        return 7\n    if value < floor:\n        return 9\n    return value\n";

/// A changed line inside a wrapped condition is that condition, not a line
/// after it.
#[test]
fn a_wrapped_condition_is_not_an_earlier_arm_of_itself() -> Result<(), String> {
    let old = "def f(n, on=True):\n    if (on and\n            n > 5):\n        return 'big'\n    return 'small'\n";
    let new = old.replace("n > 5", "n >= 5");
    credited(old, &new, "n >=", &["assert f(5) == 'big'"])
}

#[test]
fn a_call_an_earlier_return_takes_is_no_boundary_witness() -> Result<(), String> {
    let new = EXITS.replace("value < floor", "value <= floor");
    let reason = "it leaves `f` at the earlier `if flag`";
    refused(
        EXITS,
        &new,
        "value <=",
        &["assert f(2, 2, True) == 7"],
        reason,
    )?;
    // Another call that reaches the line off the boundary does not help.
    refused(
        EXITS,
        &new,
        "value <=",
        &["assert f(2, 2, True) == 7", "assert f(5, 2) == 5"],
        reason,
    )?;
    let one_line = |source: &str| source.replace("if flag:\n        return 7", "if flag: return 7");
    refused(
        &one_line(EXITS),
        &one_line(&new),
        "value <=",
        &["assert f(2, 2, True) == 7"],
        reason,
    )?;
    let equal = |source: &str| source.replace("if flag:", "if value == 2:");
    refused(
        &equal(EXITS),
        &equal(&new),
        "value <=",
        &["assert f(2, 2) == 7"],
        "it leaves `f` at the earlier `if value == 2`",
    )?;
    // Controls: the exit is not taken, or the parameter it reads changes first.
    credited(EXITS, &new, "value <=", &["assert f(2, 2) == 9"])?;
    credited(EXITS, &new, "value <=", &["assert f(2, 2, False) == 9"])?;
    let rebound =
        |source: &str| source.replace("    if flag:", "    flag = not flag\n    if flag:");
    credited(
        &rebound(EXITS),
        &rebound(&new),
        "value <=",
        &["assert f(2, 2, True) == 9"],
    )
}

const RAISES: &str =
    "def f(n, k=1):\n    k += 1\n    if n > 5:\n        return 'big'\n    return 'small'\n";

#[test]
fn a_call_shown_to_raise_before_the_condition_is_no_boundary_witness() -> Result<(), String> {
    let new = RAISES.replace("n > 5", "n >= 5");
    let message = "'can only concatenate str (not \"int\") to str'";
    let pinned = format!("assert str(e.value) == {message}");
    refused(
        RAISES,
        &new,
        "n >=",
        &[
            "with pytest.raises(TypeError) as e:",
            "    f(5, 'a')",
            &pinned,
        ],
        "`k += 1` raises a `TypeError` for its argument before the changed line in `f`",
    )?;
    let elsewhere = "assert f(9) == 'big'";
    refused(
        RAISES,
        &new,
        "n >=",
        &[elsewhere, "with pytest.raises(TypeError):", "    f(5, 'a')"],
        "`k += 1` raises a `TypeError`",
    )?;
    for call in ["    f(5, 1, 2)", "    f(5, depth=1)", "    f(5, n=5)"] {
        refused(
            RAISES,
            &new,
            "n >=",
            &[elsewhere, "with pytest.raises(TypeError):", call],
            "it does not fit the signature of `f`",
        )?;
    }
    refused(
        RAISES,
        &new,
        "n >=",
        &[elsewhere, "pytest.raises(TypeError, f, 5, 1, 2)"],
        "observed n values: 9",
    )?;
    // Controls: the call returns, with the step before the condition.
    credited(RAISES, &new, "n >=", &["assert f(5, 1) == 'big'"])?;
    credited(RAISES, &new, "n >=", &["assert f(n=5, k=1) == 'big'"])
}

const BOUND_RAISES: &str = "def f(n, k=1):\n    k += 1\n    if n > 5:\n        raise ValueError('too big')\n    return 'small'\n";

/// A raise from the changed arm is what the test asserts: it reached the line.
#[test]
fn a_raise_from_the_changed_arm_keeps_the_witness() -> Result<(), String> {
    let new = BOUND_RAISES.replace("n > 5", "n >= 5");
    let test = [
        "with pytest.raises(ValueError, match='too big'):",
        "    f(5)",
    ];
    credited(BOUND_RAISES, &new, "n >=", &test)?;
    let plain = |source: &str| source.replace("    k += 1\n", "    limit = k\n");
    credited(&plain(BOUND_RAISES), &plain(&new), "n >=", &test)
}

const STATIC: &str = "class Box:\n    @staticmethod\n    def f(n, skip=False):\n        if skip:\n            return 'none'\n        if n > 5:\n            return 'big'\n        return 'small'\n";

#[test]
fn a_method_owner_is_read_the_same_way() -> Result<(), String> {
    let new = STATIC.replace("n > 5", "n >= 5");
    let run = |call: &str| -> Result<Value, String> {
        let test = format!("from size import Box\n\n\ndef test_f():\n    assert {call}\n");
        finding(STATIC, &new, "n >=", &test)
    };
    // A method owner's condition edit is not credited by alignment either
    // way, so the witness is read off the finding's observed values.
    let witness = |finding: &Value| {
        finding["activation"]["observed_values"]
            .as_array()
            .is_some_and(|values| values.iter().any(|value| value["value"] == "n == 5"))
    };
    let skipped = run("Box.f(5, True) == 'none'")?;
    if witness(&skipped) || skipped["classification"] == "exposed" {
        return Err(format!("the call returns first: {skipped}"));
    }
    let reached = run("Box.f(5) == 'big'")?;
    if !witness(&reached) {
        return Err(format!("the call reaches the line: {reached}"));
    }
    Ok(())
}

const STEP: &str =
    "def f(n, k=1):\n    k += 1\n    if n > 5:\n        return 'big'\n    return 'small'\n";

/// A call is dropped only when it is shown to raise first. What the test
/// expects to raise, and a `try` around an assertion, say nothing about that.
#[test]
fn a_call_not_shown_to_raise_keeps_the_witness() -> Result<(), String> {
    let arm = |source: &str, body: &str| source.replace("return 'big'", body);
    let new = STEP.replace("n > 5", "n >= 5");
    for (body, expected) in [
        ("raise ValueError('big')", "Exception"),
        ("err = ValueError('big'); raise err", "ValueError"),
        ("raise KeyError('big')", "LookupError"),
        ("return 1 // 0", "ZeroDivisionError"),
        ("raise Error.of('big')", "Error"),
    ] {
        let raises = format!("with pytest.raises({expected}):");
        let finding = finding(
            &arm(STEP, body),
            &arm(&new, body),
            "n >=",
            &test_of(&[&raises, "    f(5)"]),
        )?;
        if finding.to_string().contains("raises a `TypeError`")
            || finding["missing"].to_string().contains("observed n values")
        {
            return Err(format!("`{body}` keeps the witness: {finding}"));
        }
    }
    credited(
        STEP,
        &new,
        "n >=",
        &[
            "try:",
            "    assert f(5) == 'big'",
            "except OSError:",
            "    raise",
        ],
    )?;
    // `%` and `*` accept a string, so neither is shown to raise.
    let formats = |source: &str| source.replace("k += 1", "k %= 1");
    credited(
        &formats(STEP),
        &formats(&new),
        "n >=",
        &["assert f(5, '%d') == 'big'"],
    )
}

/// The `TypeError` comes from the step above, not from the later `raise` of
/// the same class.
#[test]
fn an_earlier_type_error_is_no_witness_for_a_later_raise() -> Result<(), String> {
    let old = "def f(n, k=1):\n    k += 1\n    if n > 5:\n        raise TypeError('big')\n    return 'small'\n";
    let new = old.replace("n > 5", "n >= 5");
    refused(
        old,
        &new,
        "n >=",
        &[
            "assert f(9, 1) == 'small'",
            "with pytest.raises(TypeError, match='str'):",
            "    f(5, 'a')",
        ],
        "`k += 1` raises a `TypeError`",
    )
}

const ROUTED: &str = "def f(n):\n    if n > 9:\n        return 'huge'\n    elif n > 3:\n        return 'big'\n    return 's'\n";

/// The gap says no input reaches the arm, so it needs every use of the owner
/// to be a call it read.
#[test]
fn an_owner_used_other_than_by_a_read_call_keeps_the_verdict() -> Result<(), String> {
    let new = ROUTED.replace("'big'", "'bigger'");
    let verdict = |module: &str, other: &str| -> Result<bool, String> {
        let test = format!(
            "import functools\nfrom size import f\n{module}\n\ndef test_huge():\n    assert f(10) == 'huge'\n\n\ndef test_other():\n    {other}\n"
        );
        let finding = finding(ROUTED, &new, "'bigger'", &test)?;
        Ok(finding["missing"]
            .to_string()
            .contains("leaves the changed line unexecuted"))
    };
    for other in [
        "assert list(map(f, [5])) == ['bigger']",
        "g = f; assert g(5) == 'bigger'",
        "assert functools.partial(f, 5)() == 'bigger'",
        "table = {'a': f}; assert table['a'](5) == 'bigger'",
        "assert f(5) in {'bigger'}",
        "assert f(5)",
        "assert globals()['f'](5) == 'bigger'",
    ] {
        if verdict("", other)? {
            return Err(format!("`{other}` may reach the arm"));
        }
    }
    for module in ["g = f\n", "\ndef run(n):\n    return f(n)\n"] {
        let call = if module.contains("def") { "run" } else { "g" };
        if verdict(module, &format!("assert {call}(5) == 'bigger'"))? {
            return Err(format!("`{module}` may reach the arm"));
        }
    }
    // Control: only direct calls, all read.
    if !verdict("", "assert f(11) == 'huge'")? {
        return Err("direct calls alone never reach the arm".to_string());
    }
    Ok(())
}

#[test]
fn an_arm_no_number_enters_asks_for_no_input() -> Result<(), String> {
    let without = ARMS.replace("    elif n > 5:\n        return 'big'\n", "");
    let test = test_of(&["assert f(5) == 'mid'", "assert f(6) == 'mid'"]);
    let body = finding(&without, ARMS, "'big'", &test)?;
    let missing = body["missing"][0].as_str().unwrap_or("");
    if body["classification"] != "weakly_exposed"
        || !missing.contains("no test input can run the changed line")
        || body["missing_discriminators"]
            .as_array()
            .is_some_and(|facts| !facts.is_empty())
        || !body["python_repair_card"].is_null()
    {
        return Err(format!(
            "an unreachable arm has no input to ask for: {body}"
        ));
    }
    // An arm a number can enter names the whole way in, its own condition too.
    let new = ROUTED.replace("'big'", "'bigger'");
    let body = finding(
        ROUTED,
        &new,
        "'bigger'",
        &test_of(&["assert f(10) == 'huge'"]),
    )?;
    if body["classification"] != "weakly_exposed"
        || body["missing_discriminators"][0]["value"] != "not (n > 9) and n > 3"
    {
        return Err(format!("expected the whole way into the arm: {body}"));
    }
    // A literal on the left is read the same way.
    let flipped = |source: &str| source.replace("n > 3", "3 < n").replace("n > 5", "5 < n");
    let body = finding(&flipped(&without), &flipped(ARMS), "'big'", &test)?;
    if !body["missing"][0]
        .as_str()
        .unwrap_or("")
        .contains("no test input can run the changed line")
    {
        return Err(format!("`5 < n` under `3 < n` is never entered: {body}"));
    }
    // `==` and `!=` are decided like the orderings: only -2 gets past the
    // first arm, and -2 is not above 5.
    let old = "def f(n):\n    if n != -2:\n        return 'huge'\n    elif n > 5:\n        return 'big'\n    return 's'\n";
    let body = finding(
        old,
        &old.replace("'big'", "'bigger'"),
        "'bigger'",
        &test_of(&["assert f(10) == 'huge'"]),
    )?;
    if !body["missing"][0]
        .as_str()
        .unwrap_or("")
        .contains("no test input can run the changed line")
    {
        return Err(format!("no number gets past `n != -2` and above 5: {body}"));
    }
    // A way in that is more than plain comparisons is not spelled: part of it
    // would name inputs that do not run the line, so no input and no repair
    // card is offered.
    for (arm, guard) in [
        ("n < 0 or n > 5", ""),
        ("n % 2 == 1", ""),
        ("n > 3", "    if n <= 5:\n        return 'x'\n"),
    ] {
        let old = format!(
            "def f(n):\n{guard}    if n > 9:\n        return 'huge'\n    elif {arm}:\n        return 'big'\n    return 's'\n"
        );
        let new = old.replace("'big'", "'bigger'");
        let body = finding(
            &old,
            &new,
            "'bigger'",
            &test_of(&["assert f(10) == 'huge'"]),
        )?;
        if body["classification"] != "weakly_exposed"
            || body["missing_discriminators"]
                .as_array()
                .is_some_and(|facts| !facts.is_empty())
            || !body["python_repair_card"].is_null()
            || !body["missing"][0]
                .as_str()
                .unwrap_or("")
                .contains("some by an earlier arm (`n > 9`)")
        {
            return Err(format!("expected no input to be named: {body}"));
        }
    }
    Ok(())
}

#[test]
fn a_forwarder_call_that_enters_the_arm_keeps_credit() -> Result<(), String> {
    let old = format!("{ROUTED}\n\ndef wrap(n):\n    return f(n)\n");
    let new = old.replace("'big'", "'bigger'");
    let head = "from size import f, wrap\n\n\ndef test_f():\n    assert f(10) == 'huge'\n\n\ndef test_wrap():\n";
    let body = finding(
        &old,
        &new,
        "'bigger'",
        &format!("{head}    assert wrap(5) == 'bigger'\n"),
    )?;
    if body["classification"] != "exposed" {
        return Err(format!("`wrap(5)` runs the changed arm: {body}"));
    }
    // Control: the forwarded input is taken by the earlier arm as well.
    let body = finding(
        &old,
        &new,
        "'bigger'",
        &format!("{head}    assert wrap(11) == 'huge'\n"),
    )?;
    if body["classification"] != "weakly_exposed" {
        return Err(format!("no call enters the changed arm: {body}"));
    }
    Ok(())
}

#[test]
fn a_nested_function_of_the_owners_name_excludes_no_call() -> Result<(), String> {
    let old = "def f(n):\n    def f(n):\n        if n == 5:\n            return 'inner'\n        return 'x'\n    if n > 5:\n        return 'big'\n    return 'small'\n";
    let new = old.replace("n > 5", "n >= 5");
    credited(old, &new, "n >= 5", &["assert f(5) == 'big'"])
}

const BETWEEN: &str = "def f(n):\n    if n == 99.5:\n        return 'special'\n    if n >= 100:\n        return 'big'\n    return 'small'\n";

#[test]
fn a_call_that_leaves_early_is_no_witness_between_moved_bounds() -> Result<(), String> {
    let new = BETWEEN.replace("n >= 100", "n > 99");
    let pins = ["assert f(99) == 'small'", "assert f(100) == 'big'"];
    let alone = finding(BETWEEN, &new, "n > 99", &test_of(&pins))?;
    let with_early = finding(
        BETWEEN,
        &new,
        "n > 99",
        &test_of(&[pins[0], pins[1], "assert f(99.5) == 'special'"]),
    )?;
    if alone["classification"] != with_early["classification"]
        || alone["missing"] != with_early["missing"]
    {
        return Err(format!(
            "`f(99.5)` never reaches the line, so it changes nothing: {alone} vs {with_early}"
        ));
    }
    Ok(())
}

#[test]
fn a_shifted_bound_an_earlier_exit_takes_is_no_target() -> Result<(), String> {
    let old = "def f(n):\n    if n > 99:\n        return 'big'\n    if n >= 100:\n        return 'b2'\n    return 'small'\n";
    let new = old.replace("n >= 100", "n > 99 ");
    let body = finding(
        old,
        &new,
        "n > 99 ",
        &test_of(&["assert f(99) == 'small'", "assert f(100) == 'big'"]),
    )?;
    if body["classification"] != "exposed" || body.to_string().contains("n == 100") {
        return Err(format!("no call can place 100 on the line: {body}"));
    }
    Ok(())
}
