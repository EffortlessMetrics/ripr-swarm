//! A guarded-arm reading says every observed input leaves the changed line
//! unexecuted. Its rows come from owner calls only. A strong test that calls a
//! pure same-module forwarder of the owner (#19203, `parse(s)` returning
//! `to_int(s)`) passes the owner its own input, so that call is read as an
//! owner row: an input that enters the changed arm refuses the reading, one
//! that does not keeps it. A caller test with only a weak assertion, or no
//! caller test at all, keeps the reading and its "add a test input" advice. A
//! caller that is not a pure forwarder keeps the reading too, but its test may
//! already pass that input, so the finding names the test instead (#21949).
//! The predicate boundary reading reads forwarded calls the same way (#19441).
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const GUARD_SOURCE: &str = "def to_int(s):\n    if s == \"x\":\n        r = -2\n    else:\n        r = 4\n    return r\n\n\ndef parse(s):\n    return to_int(s)\n";
const GUARD_DIFF: &str = "diff --git a/app.py b/app.py\nindex 0000000..1111111 100644\n--- a/app.py\n+++ b/app.py\n@@ -1,6 +1,6 @@\n def to_int(s):\n     if s == \"x\":\n-        r = -1\n+        r = -2\n     else:\n         r = 4\n     return r\n";
const DIRECT_TEST: &str =
    "from app import parse, to_int\n\n\ndef test_to_int():\n    assert to_int(\"4\") == 4\n";

const GET_SOURCE: &str = "TABLE = {\"a\": 1}\n\n\ndef look(k):\n    return TABLE.get(k, -1)\n\n\ndef lookup(k):\n    return look(k)\n";
const GET_DIFF: &str = "diff --git a/app.py b/app.py\nindex 0000000..1111111 100644\n--- a/app.py\n+++ b/app.py\n@@ -2,4 +2,4 @@ TABLE = {\"a\": 1}\n \n \n def look(k):\n-    return TABLE.get(k, 0)\n+    return TABLE.get(k, -1)\n";
const GET_DIRECT_TEST: &str =
    "from app import look, lookup\n\n\ndef test_look():\n    assert look(\"a\") == 1\n";

const UNREAD_ROUTE: &str = "`test_parse_bad` in tests/test_app.py reaches `to_int` through `parse`";
const UNENTERED_ADVICE: &str = "every observed input leaves the";

fn check(label: &str, source: &str, diff: &str, test: &str) -> Result<String, String> {
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-py-caller-rows-{label}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir: {error}"))?;
    for (path, text) in [
        ("pyproject.toml", "[project]\nname = \"rows\"\n"),
        ("app.py", source),
        ("change.diff", diff),
        ("tests/test_app.py", test),
    ] {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let output = run(&root)?;
    let _ = fs::remove_dir_all(&root);
    Ok(output)
}

fn run(root: &Path) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "human-full",
        ])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn is_exposed(out: &str) -> bool {
    out.contains("Static exposure\n  exposed (")
}

#[test]
fn strong_caller_test_entering_the_arm_refuses_the_unentered_reading() -> Result<(), String> {
    let test = format!("{DIRECT_TEST}\n\ndef test_parse_bad():\n    assert parse(\"x\") == -1\n");
    let out = check("strong", GUARD_SOURCE, GUARD_DIFF, &test)?;
    if out.contains(UNENTERED_ADVICE) || !is_exposed(&out) {
        return Err(format!(
            "a strong test already sends \"x\" through `parse`, so the arm is not shown unentered:\n{out}"
        ));
    }
    Ok(())
}

#[test]
fn strong_caller_test_refuses_the_unreached_get_default_reading() -> Result<(), String> {
    let test = format!(
        "{GET_DIRECT_TEST}\n\ndef test_lookup_missing():\n    assert lookup(\"z\") == -1\n"
    );
    let out = check("get", GET_SOURCE, GET_DIFF, &test)?;
    if out.contains(UNENTERED_ADVICE) || !is_exposed(&out) {
        return Err(format!(
            "a strong test already reaches the default through `lookup`:\n{out}"
        ));
    }
    Ok(())
}

#[test]
fn weak_caller_test_keeps_the_unentered_reading() -> Result<(), String> {
    let test =
        format!("{DIRECT_TEST}\n\ndef test_parse_bad():\n    assert parse(\"x\") is not None\n");
    let out = check("weak", GUARD_SOURCE, GUARD_DIFF, &test)?;
    if !out.contains(UNENTERED_ADVICE) || is_exposed(&out) {
        return Err(format!(
            "a weak caller test cannot tell the edit apart, so the reading should stay:\n{out}"
        ));
    }
    Ok(())
}

#[test]
fn no_caller_test_keeps_the_unentered_reading() -> Result<(), String> {
    let out = check("none", GUARD_SOURCE, GUARD_DIFF, DIRECT_TEST)?;
    if !out.contains(UNENTERED_ADVICE) || is_exposed(&out) {
        return Err(format!(
            "with only the direct test, no observed input enters the arm:\n{out}"
        ));
    }
    Ok(())
}

#[test]
fn skipped_strong_caller_test_keeps_the_unentered_reading() -> Result<(), String> {
    let test = format!(
        "import pytest\n{DIRECT_TEST}\n\n@pytest.mark.skip(reason=\"disabled\")\ndef test_parse_bad():\n    assert parse(\"x\") == -1\n"
    );
    let out = check("skipped", GUARD_SOURCE, GUARD_DIFF, &test)?;
    if !out.contains(UNENTERED_ADVICE) || is_exposed(&out) {
        return Err(format!(
            "a skipped caller test sends no observed input, so the reading should stay:\n{out}"
        ));
    }
    Ok(())
}

#[test]
fn unrelated_exact_assertion_beside_a_weak_caller_check_keeps_the_reading() -> Result<(), String> {
    let test = format!(
        "{DIRECT_TEST}\n\ndef test_parse_bad():\n    assert parse(\"x\") is not None\n    assert len(\"abc\") == 3\n"
    );
    let out = check("mixed", GUARD_SOURCE, GUARD_DIFF, &test)?;
    if !out.contains(UNENTERED_ADVICE) || is_exposed(&out) {
        return Err(format!(
            "the exact assertion does not observe `parse`, so the reading should stay:\n{out}"
        ));
    }
    Ok(())
}

#[test]
fn cross_module_strong_caller_test_keeps_the_unentered_reading() -> Result<(), String> {
    // The caller lives in another module and its input ("gold") is in the
    // table, so the changed default is never reached (corpus row
    // py-shapes-relative-import-missing-tier).
    let root: PathBuf =
        std::env::temp_dir().join(format!("ripr-py-caller-rows-xmod-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir: {error}"))?;
    for (path, text) in [
        ("pyproject.toml", "[project]\nname = \"rows\"\n"),
        (
            "table.py",
            "TABLE = {\"gold\": 10, \"silver\": 5}\n\n\ndef lookup(tier):\n    return TABLE.get(tier, 1)\n",
        ),
        (
            "quote.py",
            "from table import lookup\n\n\ndef quote(tier, units):\n    return lookup(tier) * units\n",
        ),
        (
            "change.diff",
            "diff --git a/table.py b/table.py\nindex 0000000..1111111 100644\n--- a/table.py\n+++ b/table.py\n@@ -2,4 +2,4 @@ TABLE = {\"gold\": 10, \"silver\": 5}\n \n \n def lookup(tier):\n-    return TABLE.get(tier, 0)\n+    return TABLE.get(tier, 1)\n",
        ),
        (
            "tests/test_rates.py",
            "from table import lookup\nfrom quote import quote\n\n\ndef test_quote_gold():\n    assert quote(\"gold\", 3) == 30\n\n\ndef test_lookup_silver():\n    assert lookup(\"silver\") == 5\n",
        ),
    ] {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let out = run(&root)?;
    let _ = fs::remove_dir_all(&root);
    if is_exposed(&out) || !out.contains("TABLE.get(tier, 1)") {
        return Err(format!(
            "a cross-module caller whose input misses the default must not credit the edit:\n{out}"
        ));
    }
    Ok(())
}

/// The forwarder's input decides, not its presence: `parse("4")` forwards
/// "4", which leaves the changed arm unentered like the direct row.
#[test]
fn strong_forwarder_test_missing_the_arm_keeps_the_unentered_reading() -> Result<(), String> {
    let test = format!("{DIRECT_TEST}\n\ndef test_parse_four():\n    assert parse(\"4\") == 4\n");
    let out = check("fwd-miss", GUARD_SOURCE, GUARD_DIFF, &test)?;
    if is_exposed(&out) || !out.contains(UNENTERED_ADVICE) {
        return Err(format!(
            "a forwarded input that misses the arm must keep the reading:\n{out}"
        ));
    }
    Ok(())
}

/// A caller that replaces its input is not a forwarder: `parse("x")` runs
/// `to_int("y")`, which misses the arm, so the reading stands. No input is asked
/// for: ripr does not read what the caller passes.
#[test]
fn caller_that_replaces_its_input_keeps_the_unentered_reading() -> Result<(), String> {
    let source = GUARD_SOURCE.replace("return to_int(s)\n", "return to_int(\"y\")\n");
    let test = format!("{DIRECT_TEST}\n\ndef test_parse_bad():\n    assert parse(\"x\") == 4\n");
    let out = check("replaced", &source, GUARD_DIFF, &test)?;
    if is_exposed(&out) || !out.contains(UNREAD_ROUTE) || out.contains(UNENTERED_ADVICE) {
        return Err(format!(
            "a caller that replaces its input must keep the reading:\n{out}"
        ));
    }
    Ok(())
}

/// A caller with its own guard is not a forwarder: `parse("x")` returns
/// before it calls the owner.
#[test]
fn caller_with_its_own_guard_keeps_the_unentered_reading() -> Result<(), String> {
    let source = GUARD_SOURCE.replace(
        "return to_int(s)\n",
        "if s == \"x\":\n        return 0\n    return to_int(s)\n",
    );
    let test = format!("{DIRECT_TEST}\n\ndef test_parse_bad():\n    assert parse(\"x\") == 0\n");
    let out = check("guarded", &source, GUARD_DIFF, &test)?;
    if is_exposed(&out) || !out.contains(UNREAD_ROUTE) || out.contains(UNENTERED_ADVICE) {
        return Err(format!(
            "a caller with its own guard must keep the reading:\n{out}"
        ));
    }
    Ok(())
}

/// A forwarder imported under another name is still read through its alias.
#[test]
fn aliased_forwarder_entering_the_arm_refuses_the_unentered_reading() -> Result<(), String> {
    let test = format!(
        "from app import parse as p\n{DIRECT_TEST}\n\ndef test_parse_bad():\n    assert p(\"x\") == -2\n"
    );
    let out = check("alias", GUARD_SOURCE, GUARD_DIFF, &test)?;
    if out.contains(UNENTERED_ADVICE) {
        return Err(format!(
            "an aliased forwarder call entering the arm must refuse the reading:\n{out}"
        ));
    }
    Ok(())
}

// #19441: the predicate boundary reading has the same row-set hole. Its rows
// come from owner calls only, so a strong test that calls a pure forwarder
// on the boundary was told to add the input it already passes.
const BOUNDARY_SOURCE: &str =
    "def big(x):\n    return x >= 10\n\n\ndef check(x):\n    return big(x)\n";
const BOUNDARY_DIFF: &str = "diff --git a/app.py b/app.py\nindex 0000000..1111111 100644\n--- a/app.py\n+++ b/app.py\n@@ -1,2 +1,2 @@\n def big(x):\n-    return x > 10\n+    return x >= 10\n";
const BOUNDARY_DIRECT_TEST: &str =
    "from app import big, check\n\n\ndef test_big():\n    assert big(20) is True\n";
const BOUNDARY_ADVICE: &str =
    "does not place a related test input at the changed predicate boundary";

#[test]
fn strong_forwarder_test_on_the_boundary_refuses_the_boundary_reading() -> Result<(), String> {
    let test = format!(
        "{BOUNDARY_DIRECT_TEST}\n\ndef test_check_edge():\n    assert check(10) is False\n"
    );
    let out = check("boundary-on", BOUNDARY_SOURCE, BOUNDARY_DIFF, &test)?;
    if out.contains(BOUNDARY_ADVICE) || !is_exposed(&out) {
        return Err(format!(
            "a strong test already passes 10 to `big` through `check`:\n{out}"
        ));
    }
    Ok(())
}

#[test]
fn strong_forwarder_test_off_the_boundary_keeps_the_boundary_reading() -> Result<(), String> {
    let test =
        format!("{BOUNDARY_DIRECT_TEST}\n\ndef test_check_far():\n    assert check(30) is True\n");
    let out = check("boundary-off", BOUNDARY_SOURCE, BOUNDARY_DIFF, &test)?;
    if !out.contains(BOUNDARY_ADVICE) || is_exposed(&out) {
        return Err(format!(
            "no strong call, direct or forwarded, sits on the boundary:\n{out}"
        ));
    }
    Ok(())
}

#[test]
fn caller_that_shifts_its_input_keeps_the_boundary_reading() -> Result<(), String> {
    let source = BOUNDARY_SOURCE.replace("return big(x)", "return big(x + 1)");
    let test = format!(
        "{BOUNDARY_DIRECT_TEST}\n\ndef test_check_edge():\n    assert check(10) is False\n"
    );
    let out = check("boundary-shift", &source, BOUNDARY_DIFF, &test)?;
    if !out.contains(BOUNDARY_ADVICE) || is_exposed(&out) {
        return Err(format!(
            "`check` changes its input, so its call says nothing certain about the input `big` gets:\n{out}"
        ));
    }
    Ok(())
}
