//! #6482: an `assert_eq!` in a test-local check helper the test calls on
//! an eager path is admitted as if it were the test's own; every other
//! helper shape stays refused.

use super::*;
use crate::analysis::facts::build_index;
use crate::analysis::syntax::parser_oracles_for_function;
use std::error::Error;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

const TIP_LIB: &str = "pub fn with_tip(bill: u64, tip: u64) -> u64 {\n    tip + bill\n}\n\n";

/// The #6482 shape. The helper's parameters share no token with the
/// changed `tip + bill`, so only the owner pin can confirm it.
const HELPER: &str = "    fn check_tip(b: u64, t: u64, want: u64) {\n        assert_eq!(with_tip(b, t), want);\n    }\n";

const CALLS: &str = "check_tip(40, 6, 46);\n        check_tip(10, 0, 10);";

/// The shared fixture index plus one resolved `include!` parent, so the
/// role-composition pass can build the Include edge the include-fragment
/// tests need (#14537).
fn index_with_include(files: &[(&str, &str)], child: &str, parent: &str) -> RustIndex {
    let mut index = super::index(files);
    index.include_parents.insert(
        PathBuf::from(child),
        crate::analysis::facts::ResolvedIncludeParent {
            parent: PathBuf::from(parent),
            requires_test: true,
        },
    );
    crate::analysis::facts::compose_fixture_source_roles(&mut index, Path::new(""));
    index
}

fn module(helper: &str, body: &str) -> String {
    format!(
        "{TIP_LIB}#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{helper}\n    #[test]\n    fn tip_is_added() {{\n        {body}\n    }}\n}}\n"
    )
}

/// What the owner-pin authority decides for the helper's assertion:
/// `(shared equality admission, owner-return pin)`.
fn helper_assertion_admitted(source: &str) -> Result<(bool, bool), String> {
    let index = index(&[(LIB, source)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "tip_is_added")
        .ok_or("premise: `tip_is_added` is indexed")?;
    let helper = index
        .functions()
        .iter()
        .find(|function| function.name == "check_tip")
        .ok_or("premise: `check_tip` is indexed")?;
    let assertion = parser_oracles_for_function(&helper.body, helper.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(with_tip("))
        .ok_or("premise: the helper's assert_eq! parses")?;
    let owner = owner(&index, "with_tip");
    let probe = return_probe(owner, "tip + bill");
    let pin = OwnerReturnPin::establish(&probe, owner, &index)
        .ok_or("premise: the free owner establishes a pin")?;
    let syntax = OwnerPinSyntax::default();
    let shared = syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None);
    let pinned = pin.admits(test, &assertion, &index, &|_, _| false, &syntax);
    Ok((shared, pinned))
}

#[test]
fn an_eagerly_called_local_check_helper_lends_its_assertion() -> Result<(), String> {
    assert_eq!(
        helper_assertion_admitted(&module(HELPER, CALLS))?,
        (true, true)
    );
    // `#[track_caller]` changes only the reported panic location.
    let tracked = format!("    #[track_caller]\n{HELPER}");
    assert_eq!(
        helper_assertion_admitted(&module(&tracked, CALLS))?,
        (true, true)
    );
    // One eager call is enough; a further deferred call adds nothing.
    let mixed = format!("{CALLS}\n        if false {{ check_tip(1, 1, 3); }}");
    assert_eq!(
        helper_assertion_admitted(&module(HELPER, &mixed))?,
        (true, true)
    );
    // A loop over a non-empty constant-row table runs its body (#5328), as
    // for the test's own assertion.
    assert_eq!(
        helper_assertion_admitted(&module(
            HELPER,
            "for (b, t, w) in [(40, 6, 46)] { check_tip(b, t, w); }"
        ))?,
        (true, true)
    );
    Ok(())
}

/// #14116: a fallible check helper (`fn check(..) -> Result<..> { x?;
/// assert_eq!(..); Ok(()) }`) lends its assertion when every eager call is
/// `check(..)?` in a `Result` test. An error that skips the assertion then
/// fails the test, so the assertion cannot be skipped while the test passes.
#[test]
fn a_fallible_helper_whose_errors_fail_the_test_lends_its_assertion() -> Result<(), String> {
    let result_test = |helper: &str, body: &str| {
        module(helper, body).replace(
            "fn tip_is_added() {",
            "fn tip_is_added() -> Result<(), String> {",
        )
    };
    let fallible = |early: &str| {
        format!(
            "    fn check_tip(b: u64, t: u64, want: u64) -> Result<(), String> {{\n        {early}\n        assert_eq!(with_tip(b, t), want);\n        Ok(())\n    }}\n"
        )
    };
    let helper = fallible("Ok::<(), String>(())?;");
    let propagated = "check_tip(40, 6, 46)?;\n        check_tip(10, 0, 10)?;\n        Ok(())";
    assert_eq!(
        helper_assertion_admitted(&result_test(&helper, propagated))?,
        (true, true)
    );
    for body in [
        // A loop over a non-empty array still runs each propagated call.
        "for (b, t, w) in [(40, 6, 46)] { check_tip(b, t, w)?; }\n        Ok(())",
        // A deferred call that discards the error lends nothing and refuses
        // nothing.
        "check_tip(40, 6, 46)?;\n        if false { let _ = check_tip(1, 1, 3); }\n        Ok(())",
    ] {
        assert_eq!(
            helper_assertion_admitted(&result_test(&helper, body))?,
            (true, true),
            "{body}"
        );
    }
    // An eager call whose error does not leave the test refuses the loan:
    // the helper's `?` could skip the assertion there and the test still
    // pass. A call whose result feeds a method or another call is not eager
    // and lends nothing, as for any helper.
    for body in [
        "let _ = check_tip(40, 6, 46);\n        check_tip(10, 0, 10)?;\n        Ok(())",
        "check_tip(40, 6, 46);\n        check_tip(10, 0, 10)?;\n        Ok(())",
        "check_tip(40, 6, 46).ok();\n        Ok(())",
        "check_tip(40, 6, 46).unwrap_or(());\n        Ok(())",
        "(check_tip(40, 6, 46))?;\n        Ok(())",
        "drop(check_tip(40, 6, 46));\n        Ok(())",
    ] {
        assert_eq!(
            helper_assertion_admitted(&result_test(&helper, body))?,
            (false, false),
            "{body}"
        );
    }
    // An argument runs before the helper is entered: a `return` there
    // leaves the test without calling it, for a plain helper too.
    for (helper, body) in [
        (
            helper.as_str(),
            "check_tip(match Some(40) { Some(b) => b, None => return Ok(()) }, 6, 46)?;\n        Ok(())",
        ),
        (
            HELPER,
            "check_tip(match Some(40) { Some(b) => b, None => return Ok(()) }, 6, 46);\n        Ok(())",
        ),
        (
            HELPER,
            "for b in [40] { check_tip(if b > 0 { b } else { continue }, 6, 46); }\n        Ok(())",
        ),
    ] {
        assert_eq!(
            helper_assertion_admitted(&result_test(helper, body))?,
            (false, false),
            "{body}"
        );
    }
    // A `return` skips the assertion without an error, and a closure's `?`
    // leaves only the closure: both still refuse, even when propagated.
    for early in [
        "if b == 40 { return Ok(()); }",
        "let _ = (|| -> Result<(), String> { Err(String::new())?; Ok(()) })();",
    ] {
        assert_eq!(
            helper_assertion_admitted(&result_test(&fallible(early), propagated))?,
            (false, false),
            "{early}"
        );
    }
    Ok(())
}

/// #6578 review: rstest fills a fixture parameter from a `#[fixture]`
/// outside the test, which may call the owner. Passed to the helper, it
/// becomes the helper's expected value, which the test's own expected-value
/// scan never reads, so a test with a fixture lends no helper assertion.
#[test]
fn an_rstest_test_with_a_fixture_lends_no_helper_assertion() -> Result<(), String> {
    let rstest = |fixture: &str, parameters: &str, body: &str| {
        format!(
            "{TIP_LIB}#[cfg(test)]\nmod tests {{\n    use super::*;\n    use rstest::{{fixture, rstest}};\n\n{HELPER}\n{fixture}\n    #[rstest]\n    fn tip_is_added({parameters}) {{\n        {body}\n    }}\n}}\n"
        )
    };
    // Named apart from the helper's `want`, which the test's own
    // expected-value scan would otherwise read as the fixture.
    let total = "    #[fixture]\n    fn total() -> u64 {\n        with_tip(40, 6)\n    }\n";
    // The control: an rstest test with no fixture lends the helper's
    // assertion as a `#[test]` does.
    assert!(helper_assertion_admitted(&rstest("", "", CALLS))?.1);
    // The fixture computes the owner's own value and the helper compares
    // the owner with it.
    assert!(
        !helper_assertion_admitted(&rstest(total, "total: u64", "check_tip(40, 6, total);"))?.1
    );
    // Any fixture refuses the loan, passed to the helper or not.
    assert!(!helper_assertion_admitted(&rstest(total, "total: u64", CALLS))?.1);
    Ok(())
}

#[test]
fn a_helper_call_off_the_eager_path_lends_nothing() -> Result<(), String> {
    assert_eq!(
        helper_assertion_admitted(&module(HELPER, CALLS))?,
        (true, true),
        "control"
    );
    for body in [
        "for (b, t, w) in std::iter::once((40, 6, 46)) { check_tip(b, t, w); }",
        "if true { check_tip(40, 6, 46); }",
        "let _later = || check_tip(40, 6, 46);",
        "let _ = Some(check_tip(40, 6, 46));",
        "return; check_tip(40, 6, 46);",
        "#[cfg(any())] check_tip(40, 6, 46);",
        "let _later = async { check_tip(40, 6, 46); };",
        "self::check_tip(40, 6, 46);",
        "dbg!(check_tip(40, 6, 46));",
        // A macro-shaped helper (or any untrusted macro) may hide an exit.
        "check!(40, 6, 46); check_tip(40, 6, 46);",
    ] {
        assert_eq!(
            helper_assertion_admitted(&module(HELPER, body))?,
            (false, false),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_call_that_may_not_name_the_helper_lends_nothing() -> Result<(), String> {
    assert_eq!(
        helper_assertion_admitted(&module(HELPER, CALLS))?,
        (true, true),
        "control"
    );
    for body in [
        // A local binding or nested item shadows the module's helper.
        "let check_tip = |_: u64, _: u64, _: u64| {}; check_tip(40, 6, 46);",
        "fn check_tip(_: u64, _: u64, _: u64) {} check_tip(40, 6, 46);",
        // An import in the test body may name another function.
        "use other::check_tip; check_tip(40, 6, 46);",
    ] {
        assert_eq!(
            helper_assertion_admitted(&module(HELPER, body))?,
            (false, false),
            "{body}"
        );
    }
    // A second definition elsewhere in the file makes the name ambiguous.
    let duplicate = format!(
        "{}\nmod other {{\n    fn check_tip(_: u64, _: u64, _: u64) {{}}\n}}\n",
        module(HELPER, CALLS)
    );
    assert_eq!(helper_assertion_admitted(&duplicate)?, (false, false));
    // A helper outside the test's own module is reached through an import.
    let outside = format!(
        "{TIP_LIB}{}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn tip_is_added() {{\n        {CALLS}\n    }}\n}}\n",
        HELPER.replace("\n    ", "\n").trim_start()
    );
    assert_eq!(helper_assertion_admitted(&outside)?, (false, false));
    Ok(())
}

#[test]
fn only_a_plain_helper_that_runs_to_its_end_lends_its_assertion() -> Result<(), String> {
    assert_eq!(
        helper_assertion_admitted(&module(HELPER, CALLS))?,
        (true, true),
        "control"
    );
    let assertion = "assert_eq!(with_tip(b, t), want);";
    for helper in [
        // Generic.
        format!(
            "    fn check_tip<T: Into<u64>>(b: T, t: u64, want: u64) {{ let b = b.into(); {assertion} }}\n"
        ),
        // An early exit before the assertion.
        format!(
            "    fn check_tip(b: u64, t: u64, want: u64) {{ if b == 40 {{ return; }} {assertion} }}\n"
        ),
        // A real early exit in a returned helper, rather than its return type.
        format!(
            "    fn check_tip(b: u64, t: u64, want: u64) -> Option<()> {{ None?; {assertion} Some(()) }}\n"
        ),
        // An early exit from one match arm.
        format!(
            "    fn check_tip(b: u64, t: u64, want: u64) {{ match b {{ 40 => return, _ => {{}} }} {assertion} }}\n"
        ),
        // The assertion on one match arm or `if let` branch only.
        format!(
            "    fn check_tip(b: u64, t: u64, want: u64) {{ match b {{ 40 => {{}} _ => {{ {assertion} }} }} }}\n"
        ),
        format!(
            "    fn check_tip(b: u64, t: u64, want: u64) {{ if let 40 = b {{ {assertion} }} }}\n"
        ),
        // The assertion off the helper's own eager path.
        format!(
            "    fn check_tip(b: u64, t: u64, want: u64) {{ for _ in 0..b {{ {assertion} }} }}\n"
        ),
        // A macro other than the trusted standard ones.
        format!("    fn check_tip(b: u64, t: u64, want: u64) {{ log!(); {assertion} }}\n"),
        // A cfg attribute.
        format!(
            "    #[cfg(any())]\n    fn check_tip(b: u64, t: u64, want: u64) {{ {assertion} }}\n"
        ),
        // async: its body runs only when polled.
        format!("    async fn check_tip(b: u64, t: u64, want: u64) {{ {assertion} }}\n"),
    ] {
        assert_eq!(
            helper_assertion_admitted(&module(&helper, CALLS))?,
            (false, false),
            "{helper}"
        );
    }
    Ok(())
}

#[test]
fn a_helper_that_rebinds_or_feeds_back_the_owner_is_not_a_pin() -> Result<(), String> {
    assert_eq!(
        helper_assertion_admitted(&module(HELPER, CALLS))?,
        (true, true),
        "control"
    );
    // Execution is established, but the owner's name is the helper's
    // parameter, or a call-site argument computes the expected value with
    // the owner itself.
    let parameter = "    fn check_tip(with_tip: fn(u64, u64) -> u64, want: u64) {\n        assert_eq!(with_tip(1, 2), want);\n    }\n";
    let source = module(parameter, "check_tip(|a, b| a * b, 2);");
    assert_eq!(helper_assertion_admitted(&source)?, (true, false));
    let fed_back = "check_tip(40, 6, with_tip(40, 6));";
    assert_eq!(
        helper_assertion_admitted(&module(HELPER, fed_back))?,
        (true, false)
    );
    Ok(())
}

/// The retained production path: the index's own helper crediting puts the
/// helper's assertion on the test, and the same coordinate is admitted.
#[test]
fn the_indexed_helper_assertion_is_the_admitted_one() -> Result<(), Box<dyn Error>> {
    let index = indexed(&module(HELPER, CALLS))?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "tip_is_added")
        .ok_or("premise: `tip_is_added` is indexed")?;
    let assertion = test
        .assertions
        .iter()
        .find(|assertion| assertion.text == "assert_eq!(with_tip(b, t), want);")
        .ok_or("premise: the helper's assertion is credited to the test")?;
    assert!(!(test.start_line..=test.end_line).contains(&assertion.line));
    let owner = owner(&index, "with_tip");
    let probe = return_probe(owner, "tip + bill");
    let pin = OwnerReturnPin::establish(&probe, owner, &index)
        .ok_or("premise: the free owner establishes a pin")?;
    let syntax = OwnerPinSyntax::default();
    assert!(syntax.admits_equality_assertion(&probe, Some(owner), test, assertion, &index, None));
    assert!(pin.admits(test, assertion, &index, &|_, _| false, &syntax));
    Ok(())
}

#[test]
fn returned_helpers_lend_the_indexed_panic_assertion_and_exact_loan() -> Result<(), String> {
    for (return_type, tail) in [
        ("Result<(), ()>", "Ok(())"),
        ("Result<(), ()>", "Err(())"),
        ("Option<()>", "Some(())"),
        ("u64", "46"),
    ] {
        let helper = format!(
            "    fn check_tip(b: u64, t: u64, want: u64) -> {return_type} {{\n        assert_eq!(with_tip(b, t), want);\n        {tail}\n    }}\n"
        );
        let index = indexed(&module(&helper, "let _ = check_tip(40, 6, 46);"))?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "tip_is_added")
            .ok_or("premise: caller indexed")?;
        let assertion = test
            .assertions
            .iter()
            .find(|assertion| assertion.text == "assert_eq!(with_tip(b, t), want);")
            .ok_or("premise: producer copied exact helper assertion")?;
        assert!(!(test.start_line..=test.end_line).contains(&assertion.line));
        let syntax = OwnerPinSyntax::default();
        let loan = syntax
            .helper_loan(test, assertion, &index)
            .ok_or("returned helper loan refused")?;
        assert_eq!(loan.name, "check_tip");
        assert_eq!(loan.parameters, ["b", "t", "want"]);
        assert_eq!(loan.call_lines, [test.start_line + 1]);
        assert!(loan.helper.contains(&format!("-> {return_type}")));
        let owner = owner(&index, "with_tip");
        let probe = return_probe(owner, "tip + bill");
        let pin = OwnerReturnPin::establish(&probe, owner, &index).ok_or("premise: owner pin")?;
        assert!(syntax.admits_equality_assertion(&probe, Some(owner), test, assertion, &index, None));
        assert!(pin.admits(test, assertion, &index, &|_, _| false, &syntax));
    }
    Ok(())
}

/// The producer, not only the admission, decides credit: a constant-row table
/// loop reaches `test.assertions`, while a call inside any closure, even one
/// invoked directly, is never credited to the test, so the loan stays empty.
#[test]
fn only_producer_credited_helper_calls_lend_an_assertion() -> Result<(), String> {
    let credited = |body: &str| -> Result<bool, String> {
        let index = indexed(&module(HELPER, body))?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "tip_is_added")
            .ok_or("premise: `tip_is_added` is indexed")?;
        Ok(test
            .assertions
            .iter()
            .any(|assertion| assertion.text == "assert_eq!(with_tip(b, t), want);"))
    };
    assert!(credited(CALLS)?, "control");
    assert!(credited(
        "for (b, t, w) in [(40, 6, 46)] { check_tip(b, t, w); }"
    )?);
    assert!(!credited("(|| check_tip(40, 6, 46))();")?);
    Ok(())
}

/// `source` as `src/lib.rs`, indexed through the production path, which
/// credits a check helper's assertion to the tests that call it.
fn indexed(source: &str) -> Result<RustIndex, String> {
    let root = TempRoot(std::env::temp_dir().join(format!(
        "ripr-owner-pin-helper-{}-{}",
        std::process::id(),
        NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
    )));
    fs::create_dir_all(root.0.join("src")).map_err(|err| err.to_string())?;
    fs::write(root.0.join(LIB), source).map_err(|err| err.to_string())?;
    build_index(&root.0, &[PathBuf::from(LIB)]).map_err(|err| err.to_string())
}

/// `files` as the sources of one `demo` package with a manifest, indexed
/// through the production path. The scratch root is returned because the
/// manifest proof for a `std`-rooted macro is read at admission time.
fn indexed_package(files: &[(&str, &str)]) -> Result<(TempRoot, RustIndex), String> {
    let root = TempRoot(std::env::temp_dir().join(format!(
        "ripr-owner-pin-helper-{}-{}",
        std::process::id(),
        NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
    )));
    fs::create_dir_all(root.0.join("src")).map_err(|err| err.to_string())?;
    fs::write(
        root.0.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[features]\nlang-python = []\n",
    )
    .map_err(|err| err.to_string())?;
    let mut paths = Vec::new();
    for &(path, source) in files {
        fs::write(root.0.join(path), source).map_err(|err| err.to_string())?;
        paths.push(PathBuf::from(path));
    }
    let index = build_index(&root.0, &paths).map_err(|err| err.to_string())?;
    Ok((root, index))
}

/// Removes the scratch workspace on every exit, including a failed write
/// or a panicking index build.
struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The loan's facts the boundary pairing reads (#6482): the helper's
/// parameters only when each is a plain name its body never rebinds, and
/// only the eager calls that are alone on their line.
#[test]
fn the_loan_maps_only_plain_parameters_and_lone_eager_calls() -> Result<(), String> {
    let loan = |source: &str| -> Result<Option<HelperLoan>, String> {
        let index = indexed(source)?;
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "tip_is_added")
            .ok_or("premise: `tip_is_added` is indexed")?;
        let assertion = test
            .assertions
            .iter()
            .find(|assertion| assertion.text.starts_with("assert_eq!(with_tip("))
            .ok_or("premise: the helper's assertion is credited to the test")?;
        Ok(OwnerPinSyntax::default().helper_loan(test, assertion, &index))
    };
    let plain = loan(&module(HELPER, CALLS))?.ok_or("control: the loan exists")?;
    assert_eq!(plain.name, "check_tip");
    assert_eq!(plain.parameters, ["b", "t", "want"]);
    assert_eq!(plain.call_lines.len(), 2);
    // A second call on the same line: no single call owns that line.
    let shared = loan(&module(
        HELPER,
        "check_tip(40, 6, 46); let _ = with_tip(1, 2);\n        check_tip(10, 0, 10);",
    ))?
    .ok_or("the loan still exists")?;
    assert_eq!(shared.call_lines.len(), 1);
    // A further deferred call keeps the eager call's credit but adds no
    // call line, so pairing never reads the loop's or closure's input.
    for deferred in [
        "for _ in 0..rounds() { check_tip(10, 0, 10); }",
        "for _ in 0..0 { check_tip(10, 0, 10); }",
        "let _later = || check_tip(10, 0, 10);",
    ] {
        let mixed = loan(&module(
            HELPER,
            &format!("check_tip(40, 6, 46);\n        {deferred}"),
        ))?
        .ok_or("the eager call still lends the assertion")?;
        assert_eq!(mixed.call_lines, plain.call_lines[..1], "{deferred}");
    }
    // A call in a `for` over a non-empty literal range runs on every run, so
    // it is an eager call with its own line (#17829).
    let looped = loan(&module(
        HELPER,
        "check_tip(40, 6, 46);\n        for _ in 0..1 { check_tip(10, 0, 10); }",
    ))?
    .ok_or("the eager calls still lend the assertion")?;
    assert_eq!(looped.call_lines, plain.call_lines);
    for helper in [
        // A rebound parameter no longer holds the call's argument.
        "    fn check_tip(b: u64, t: u64, want: u64) {\n        let b = b + 1;\n        assert_eq!(with_tip(b, t), want);\n    }\n",
        // A `mut` parameter may be reassigned.
        "    fn check_tip(mut b: u64, t: u64, want: u64) {\n        b += 1;\n        assert_eq!(with_tip(b, t), want);\n    }\n",
    ] {
        let rebound = loan(&module(helper, CALLS))?.ok_or("the loan exists")?;
        assert!(rebound.parameters.is_empty(), "{helper}");
    }
    // The test's own assertion borrows nothing.
    let index = indexed(&module(HELPER, "assert_eq!(with_tip(1, 2), 3);"))?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "tip_is_added")
        .ok_or("premise: `tip_is_added` is indexed")?;
    let own = test
        .assertions
        .iter()
        .find(|assertion| assertion.text == "assert_eq!(with_tip(1, 2), 3);")
        .ok_or("premise: own assertion")?;
    assert!(
        OwnerPinSyntax::default()
            .helper_loan(test, own, &index)
            .is_none()
    );
    Ok(())
}

/// A `macro_rules! assert_eq` scoped to the helper's own body rebinds the
/// borrowed invocation, though its scope never overlaps the calling test.
#[test]
fn a_helper_scoped_assert_eq_binding_refuses_the_loan() -> Result<(), String> {
    for shadow in [
        "macro_rules! assert_eq { ($a:expr, $b:expr) => {} }",
        "macro_rules! assert_eq { ($a:expr, $b:expr) => { std::assert_eq!(1, 1) }; }",
    ] {
        let helper = format!(
            "    fn check_tip(b: u64, t: u64, want: u64) {{\n        {shadow}\n        assert_eq!(with_tip(b, t), want);\n    }}\n"
        );
        assert_eq!(
            helper_assertion_admitted(&module(&helper, CALLS))?,
            (false, false),
            "{shadow}"
        );
        // The disclosure names the helper's own binding, a real rebinding,
        // not a site-less analyzer limit.
        match helper_assertion_refusal(&module(&helper, CALLS))? {
            Some(AssertionRefusal::MacroBinding { name, site, .. }) => {
                assert_eq!(name, "assert_eq", "{shadow}");
                let (_, site) = site.ok_or("the helper's binding is disclosed")?;
                assert_eq!(site.line, 10, "{shadow}");
            }
            other => return Err(format!("{shadow}: {other:?}")),
        }
    }
    Ok(())
}

/// #12461 (T1 control for #5695): a one-line helper whose scoped
/// `macro_rules! assert_eq` shares its line with the borrowed assertion must
/// still refuse the loan. `assertion_byte_range` only resolves the test's own
/// assertions, so a borrowed oracle resolves to no bytes; that
/// `(Some scope_bytes, None)` shape keeps the pre-PR conservative cover
/// instead of admitting the shadowed expansion as a genuine check.
#[test]
fn a_one_line_helper_scoped_assert_eq_binding_refuses_the_loan() -> Result<(), String> {
    for shadow in [
        "macro_rules! assert_eq { ($a:expr, $b:expr) => {} }",
        "macro_rules! assert_eq { ($a:expr, $b:expr) => { std::assert_eq!(1, 1) }; }",
    ] {
        let helper = format!(
            "    fn check_tip(b: u64, t: u64, want: u64) {{ {shadow} assert_eq!(with_tip(b, t), want); }}\n"
        );
        assert_eq!(
            helper_assertion_admitted(&module(&helper, CALLS))?,
            (false, false),
            "{shadow}"
        );
    }
    Ok(())
}

/// The disclosed refusal for the helper's assertion, as
/// [`helper_assertion_admitted`] builds it.
fn helper_assertion_refusal(source: &str) -> Result<Option<AssertionRefusal>, String> {
    let index = index(&[(LIB, source)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "tip_is_added")
        .ok_or("premise: `tip_is_added` is indexed")?;
    let helper = index
        .functions()
        .iter()
        .find(|function| function.name == "check_tip")
        .ok_or("premise: `check_tip` is indexed")?;
    let assertion = parser_oracles_for_function(&helper.body, helper.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(with_tip("))
        .ok_or("premise: the helper's assert_eq! parses")?;
    let owner = owner(&index, "with_tip");
    let probe = return_probe(owner, "tip + bill");
    Ok(OwnerPinSyntax::default().equality_assertion_refusal(
        &probe,
        Some(owner),
        test,
        &assertion,
        &index,
    ))
}

/// Whether the owner pin admits the first `assert_eq!` in `check_tip` for
/// `tip_is_added`, and whether it admits the test's own last assertion.
fn borrowed_and_own_pins(source: &str) -> Result<(bool, bool), String> {
    let index = index(&[(LIB, source)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "tip_is_added")
        .ok_or("premise: `tip_is_added` is indexed")?;
    let helper = index
        .functions()
        .iter()
        .find(|function| function.name == "check_tip")
        .ok_or("premise: `check_tip` is indexed")?;
    let borrowed = parser_oracles_for_function(&helper.body, helper.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!("))
        .ok_or("premise: the helper's assert_eq! parses")?;
    let owner = owner(&index, "with_tip");
    let pin = OwnerReturnPin::establish(&return_probe(owner, "tip + bill"), owner, &index)
        .ok_or("premise: the free owner establishes a pin")?;
    let syntax = OwnerPinSyntax::default();
    let own = test
        .assertions
        .iter()
        .rfind(|assertion| (test.start_line..=test.end_line).contains(&assertion.line))
        .is_some_and(|assertion| pin.admits(test, assertion, &index, &|_, _| false, &syntax));
    Ok((
        pin.admits(test, &borrowed, &index, &|_, _| false, &syntax),
        own,
    ))
}

/// The #6974 path and let-bound pins read the test's own bindings and
/// scope, so a borrowed helper assertion never takes them: a path the
/// helper writes is not checked against the loan, and a helper parameter
/// named like the test's `let` is not that binding.
#[test]
fn a_borrowed_assertion_takes_neither_the_path_nor_the_let_bound_pin() -> Result<(), String> {
    let path = "    fn check_tip(b: u64, t: u64, want: u64) {\n        assert_eq!(super::with_tip(b, t), want);\n    }\n";
    assert_eq!(
        borrowed_and_own_pins(&module(
            path,
            "check_tip(40, 6, 46);\n        assert_eq!(super::with_tip(1, 2), 3);"
        ))?,
        (false, true),
        "path"
    );
    let bound =
        "    fn check_tip(total: u64, want: u64) {\n        assert_eq!(total, want);\n    }\n";
    assert_eq!(
        borrowed_and_own_pins(&module(
            bound,
            "let total = with_tip(40, 6);\n        check_tip(5, 46);\n        let sum = with_tip(1, 2);\n        assert_eq!(sum, 3);"
        ))?,
        (false, true),
        "let-bound"
    );
    Ok(())
}

/// A helper that names the owner beyond its asserted call may compare the
/// owner with itself; the test-body self-comparison scan never reads the
/// helper, so the loan refuses any second mention.
#[test]
fn a_helper_that_names_the_owner_twice_lends_nothing() -> Result<(), String> {
    for helper in [
        "    fn check_tip(b: u64, t: u64) {\n        let e = with_tip(b, t);\n        assert_eq!(with_tip(b, t), e);\n    }\n",
        "    fn check_tip(b: u64, t: u64) {\n        let w = with_tip;\n        assert_eq!(with_tip(b, t), w(b, t));\n    }\n",
        "    fn check_tip(b: u64, t: u64) {\n        let e = with_tip(b, t) * 1;\n        let g = e;\n        assert_eq!(with_tip(b, t), g);\n    }\n",
        "    fn check_tip(b: u64, t: u64) {\n        let e = super::with_tip(b, t);\n        assert_eq!(with_tip(b, t), e);\n    }\n",
    ] {
        assert_eq!(
            helper_assertion_admitted(&module(helper, "check_tip(40, 6);"))?,
            (true, false),
            "{helper}"
        );
    }
    assert_eq!(
        whole_word_count("with_tip(b) + with_tips(c) + my_with_tip", "with_tip"),
        1
    );
    Ok(())
}

#[test]
fn boolean_helper_pins_require_the_existing_execution_and_identity_gates() -> Result<(), String> {
    for (prefix, call, admitted) in [
        ("", "verify(4);", true),
        ("", "if false { verify(4); }", false),
        ("", "let unused = || { verify(4); };", false),
        (
            "macro_rules! assert { ($condition:expr) => { let _ = $condition; }; }",
            "verify(4);",
            false,
        ),
    ] {
        let source = format!(
            "pub fn allowed(input: u8) -> bool {{\n    input > 3\n}}\n#[cfg(test)]\nmod tests {{\nuse super::allowed;\n{prefix}\nfn verify(input: u8) {{ assert!(allowed(input)); }}\n#[test]\nfn checks() {{ {call} }}\n}}\n"
        );
        let index = index(&[(LIB, &source)]);
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == "checks")
            .ok_or("test must be indexed")?;
        let helper = index
            .functions()
            .iter()
            .find(|function| function.name == "verify")
            .ok_or("helper must be indexed")?;
        let assertion = parser_oracles_for_function(&helper.body, helper.start_line)
            .unwrap_or_default()
            .into_iter()
            .find(|oracle| oracle.text.starts_with("assert!(allowed("))
            .ok_or("helper oracle must parse")?;
        let owner = owner(&index, "allowed");
        let probe = return_probe(owner, "input > 3");
        let pin = OwnerReturnPin::establish(&probe, owner, &index)
            .ok_or("bool return pin must establish")?;
        assert_eq!(
            pin.admits(
                test,
                &assertion,
                &index,
                &|_, _| false,
                &OwnerPinSyntax::default()
            ),
            admitted,
            "{prefix}: {call}"
        );
    }
    Ok(())
}

/// #7969: a short-circuit tail reads a helper's calls as runs, mapping
/// each owner argument through the helper's own parameter order.
fn short_circuit_helper_admitted(helper: &str, body: &str) -> Result<bool, String> {
    let source = format!(
        "pub fn both_zero(x: i32, y: i32) -> bool {{\n    x == 0 && 0 == y\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{helper}\n    #[test]\n    fn tip_is_added() {{\n        {body}\n    }}\n}}\n"
    );
    let index = index(&[(LIB, source.as_str())]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "tip_is_added")
        .ok_or("premise: the test is indexed")?;
    let helper = index
        .functions()
        .iter()
        .find(|function| function.name == "check")
        .ok_or("premise: `check` is indexed")?;
    let assertion = parser_oracles_for_function(&helper.body, helper.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(both_zero("))
        .ok_or("premise: the helper's assert_eq! parses")?;
    let owner = owner(&index, "both_zero");
    let probe = return_probe(owner, "x == 0 && 0 == y");
    let pin = OwnerReturnPin::establish(&probe, owner, &index)
        .ok_or("premise: the chain establishes a pin")?;
    Ok(pin.admits(
        test,
        &assertion,
        &index,
        &|_, _| false,
        &OwnerPinSyntax::default(),
    ))
}

#[test]
fn a_short_circuit_tail_reads_helper_calls_by_parameter() -> Result<(), String> {
    const IN_ORDER: &str = "    fn check(x: i32, y: i32, want: bool) {\n        assert_eq!(both_zero(x, y), want);\n    }\n";
    const SWAPPED: &str = "    fn check(y: i32, x: i32, want: bool) {\n        assert_eq!(both_zero(x, y), want);\n    }\n";
    for (helper, body, admitted) in [
        // `(1, 0)` stops at `x == 0`; `(0, 0)` runs the changed `0 == y`.
        (IN_ORDER, "check(1, 0, false);", false),
        (
            IN_ORDER,
            "check(1, 0, false);\n        check(0, 0, true);",
            true,
        ),
        // The helper's first parameter is `y`: `check(0, 1, ..)` passes
        // `x = 1`, and `check(1, 0, ..)` passes `x = 0`.
        (SWAPPED, "check(0, 1, false);", false),
        (SWAPPED, "check(1, 0, false);", true),
    ] {
        assert_eq!(
            short_circuit_helper_admitted(helper, body)?,
            admitted,
            "{helper}{body}"
        );
    }
    Ok(())
}

/// #14537: a predicate `assert_eq!` is admitted like the bare `assert!` for
/// the same family, under the #14463 shared-gate rule: the owner is reached
/// only through the gated `mod` declaration, so the gate cannot separate the
/// test from the owner. The bare `assert!` was already ungated for
/// `Predicate`; the equality took the context gate and was refused, so a
/// discriminating test credited the bare `assert!` instead of the equality.
#[test]
fn a_predicate_assert_eq_is_admitted_like_the_bare_assert() -> Result<(), String> {
    let lib = "#[cfg(feature = \"lang-python\")]\nmod python;\n";
    let python = "pub fn gate(value: u32) -> bool {\n    10 <= value\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        assert_eq!(gate(10), true);\n    }\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "gate" && function.file == Path::new("src/python.rs"))
        .ok_or("premise: `gate` is indexed from src/python.rs")?;
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(gate("))
        .ok_or("premise: the test's assert_eq! parses")?;
    let syntax = OwnerPinSyntax::default();
    assert!(
        syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
        "a predicate assert_eq! is admitted like the bare assert! when the owner is reached only through the gated mod"
    );
    Ok(())
}

/// #14613: the root-qualified spelling reaches targeted source provenance, which
/// must apply the same #14537 gated-`mod` skip the bare `assert_eq!` uses.
///
/// A `std`-rooted call is admitted only with the manifest proof that no
/// dependency takes the `std` name, so this premise needs a package on disk:
/// the in-memory [`index`] has no manifest and refuses the root before the
/// gated-`mod` skip is ever consulted.
#[test]
fn a_qualified_predicate_assert_eq_is_admitted_like_the_bare_assert() -> Result<(), String> {
    let lib = "#[cfg(feature = \"lang-python\")]\nmod python;\n";
    let python = "pub fn gate(value: u32) -> bool {\n    10 <= value\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        std::assert_eq!(gate(10), true);\n    }\n}\n";
    let (_root, index) = indexed_package(&[(LIB, lib), ("src/python.rs", python)])?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "gate" && function.file == Path::new("src/python.rs"))
        .ok_or("premise: `gate` is indexed from src/python.rs")?;
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = test
        .assertions
        .iter()
        .find(|assertion| assertion.text.starts_with("std::assert_eq!(gate("))
        .ok_or("premise: the test's std::assert_eq! is indexed")?;
    let syntax = OwnerPinSyntax::default();
    assert!(
        syntax.admits_equality_assertion(&probe, Some(owner), test, assertion, &index, None),
        "a qualified predicate assert_eq! is admitted like the bare assert! when the owner is reached only through the gated mod"
    );
    Ok(())
}

/// #14613: the qualified path must stay fail-closed on provably-disabled modules.
#[test]
fn a_qualified_predicate_assert_eq_in_a_known_disabled_module_is_still_refused()
-> Result<(), String> {
    let lib =
        "#[cfg(any())]\nmod python;\n\npub fn gate(value: u32) -> bool {\n    10 <= value\n}\n";
    let python = "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        std::assert_eq!(gate(10), true);\n    }\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = owner(&index, "gate");
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = test
        .assertions
        .iter()
        .find(|assertion| assertion.text.starts_with("std::assert_eq!(gate("))
        .ok_or("premise: the test's std::assert_eq! is indexed")?;
    let syntax = OwnerPinSyntax::default();
    let refusal = syntax.equality_assertion_refusal(&probe, Some(owner), test, assertion, &index);
    assert!(
        matches!(refusal, Some(AssertionRefusal::ModuleDeclaration { .. })),
        "a qualified predicate assert_eq! in a `#[cfg(any())]` module keeps the \
         module-declaration refusal (refusal={refusal:?})"
    );
    assert!(
        !syntax.admits_equality_assertion(&probe, Some(owner), test, assertion, &index, None),
        "a qualified predicate assert_eq! in a module no build compiles is not admitted"
    );
    Ok(())
}

/// #14537 repair: the shared-gate rule is not a blanket skip of the Module
/// edge. An owner the crate compiles without the gated declaration (an
/// ungated `lib.rs` item) is not reached only through it, so the
/// module-declaration refusal stays and the equality is not credited
/// (RIPR-SPEC-0197: an unknown gate grants no credit on its own).
#[test]
fn a_predicate_assert_eq_reaching_an_ungated_owner_through_a_gated_mod_is_refused()
-> Result<(), String> {
    let lib = "#[cfg(feature = \"lang-python\")]\nmod python;\n\npub fn gate(value: u32) -> bool {\n    10 <= value\n}\n";
    let python = "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        assert_eq!(crate::gate(10), true);\n    }\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = owner(&index, "gate");
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(crate::gate("))
        .ok_or("premise: the test's assert_eq! parses")?;
    let syntax = OwnerPinSyntax::default();
    let refusal = syntax.equality_assertion_refusal(&probe, Some(owner), test, &assertion, &index);
    assert!(
        matches!(refusal, Some(AssertionRefusal::ModuleDeclaration { .. })),
        "an ungated owner reached through a gated mod keeps the module-declaration refusal (refusal={refusal:?})"
    );
    assert!(
        !syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
        "a predicate assert_eq! that reaches an ungated owner through a gated mod is not admitted"
    );
    Ok(())
}

/// #14537 repair: the module-declaration exception is about the test's build
/// availability only. A predicate equality whose test shadows `assert_eq!`
/// with a local `macro_rules!` is still refused even though the owner is
/// reached only through the `cfg`-gated module that composes the test.
#[test]
fn a_gated_predicate_assert_eq_is_still_refused_when_it_is_shadowed() -> Result<(), String> {
    let lib = "#[cfg(feature = \"lang-python\")]\nmod python;\n";
    let python = "pub fn gate(value: u32) -> bool {\n    10 <= value\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        macro_rules! assert_eq { ($($tokens:tt)*) => {{}}; }\n        assert_eq!(gate(10), true);\n    }\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "gate" && function.file == Path::new("src/python.rs"))
        .ok_or("premise: `gate` is indexed from src/python.rs")?;
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(gate("))
        .ok_or("premise: the test's assert_eq! parses")?;
    let syntax = OwnerPinSyntax::default();
    let refusal = syntax.equality_assertion_refusal(&probe, Some(owner), test, &assertion, &index);
    assert!(
        matches!(
            &refusal,
            Some(AssertionRefusal::MacroBinding { name, site: Some((path, _)), .. })
                if name == "assert_eq" && path.as_path() == Path::new("src/python.rs")
        ),
        "a shadowed predicate assert_eq! is still refused as MacroBinding (refusal={refusal:?})"
    );
    assert!(
        !syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
        "a shadowed predicate assert_eq! is not admitted"
    );
    Ok(())
}

/// #14537 repair: the gated `mod` exception skips only that Module edge. An
/// include fragment further up the chain still refuses as `IncludedFile`, so
/// the exception cannot admit a fragment whose execution context is unknown.
#[test]
fn a_gated_predicate_assert_eq_in_an_include_fragment_is_still_refused() -> Result<(), String> {
    let lib = "#[cfg(feature = \"lang-python\")]\nmod python;\n\npub fn gate(value: u32) -> bool {\n    10 <= value\n}\n";
    let python = "include!(\"frag.rs\");\n";
    let frag = "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        assert_eq!(gate(10), true);\n    }\n}\n";
    let index = index_with_include(
        &[(LIB, lib), ("src/python.rs", python), ("src/frag.rs", frag)],
        "src/frag.rs",
        "src/python.rs",
    );
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = owner(&index, "gate");
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(gate("))
        .ok_or("premise: the test's assert_eq! parses")?;
    let syntax = OwnerPinSyntax::default();
    // The retry skips the refused declaration's own edge; here the refusal sits
    // above an include fragment, so the skip is the include's parent.
    let outer = syntax
        .context_refusal(test, &assertion, &index, false)
        .ok_or("premise: the include fragment refuses")?;
    let skip = syntax.module_edge_child_for_test(&outer, test, &index);
    let refusal =
        syntax.context_refusal_without_provenance(test, &assertion, &index, false, skip.as_deref());
    assert!(
        matches!(refusal, Some(AssertionRefusal::IncludedFile { .. })),
        "an include-fragment predicate assert_eq! is still refused as IncludedFile (refusal={refusal:?})"
    );
    assert!(
        !syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
        "an include-fragment predicate assert_eq! is not admitted"
    );
    Ok(())
}

/// #14537 repair: the gated `mod` exception is only for an unknown build
/// availability. A module no build compiles (`#[cfg(any())]`) keeps the
/// refusal, so a test that never runs cannot credit the equality.
#[test]
fn a_predicate_assert_eq_in_a_known_disabled_module_is_still_refused() -> Result<(), String> {
    let lib =
        "#[cfg(any())]\nmod python;\n\npub fn gate(value: u32) -> bool {\n    10 <= value\n}\n";
    let python = "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        assert_eq!(gate(10), true);\n    }\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = owner(&index, "gate");
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(gate("))
        .ok_or("premise: the test's assert_eq! parses")?;
    let syntax = OwnerPinSyntax::default();
    let refusal = syntax.equality_assertion_refusal(&probe, Some(owner), test, &assertion, &index);
    assert!(
        matches!(refusal, Some(AssertionRefusal::ModuleDeclaration { .. })),
        "a `#[cfg(any())]` module keeps the module-declaration refusal (refusal={refusal:?})"
    );
    assert!(
        !syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
        "a predicate assert_eq! in a module no build compiles is not admitted"
    );
    Ok(())
}

/// #14537 review: a value guard does not convert a provably-off module's
/// refusal into a ripr limit. Skipping the disabled declaration reads code no
/// build compiles, so what it finds is not this assertion's limit and cannot
/// withhold a gap (RIPR-SPEC-0240). The guard is `>` against an integer
/// expected operand, which is the shape `value_guard_subject` converts to
/// `ValueGuard`; the boolean cases above never reach the conversion.
#[test]
fn a_value_guarded_predicate_assert_eq_in_a_disabled_module_is_still_refused() -> Result<(), String>
{
    let lib = "#[cfg(any())]\nmod python;\n\npub fn gate(value: u32) -> u32 {\n    value + 1\n}\n";
    let python = "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        if gate(10) > 11 {\n            return;\n        }\n        assert_eq!(gate(10), 11);\n    }\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = owner(&index, "gate");
    let probe = super::predicate_probe(owner, "value + 1");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(gate("))
        .ok_or("premise: the test's assert_eq! parses")?;
    let syntax = OwnerPinSyntax::default();
    let refusal = syntax.equality_assertion_refusal(&probe, Some(owner), test, &assertion, &index);
    assert!(
        matches!(refusal, Some(AssertionRefusal::ModuleDeclaration { .. })),
        "a value-guarded predicate assert_eq! in a `#[cfg(any())]` module keeps the \
         module-declaration refusal (refusal={refusal:?})"
    );
    assert!(
        refusal
            .as_ref()
            .is_none_or(|refusal| !refusal.is_analyzer_limit()),
        "a disabled module's refusal is not a limit of ripr's reading (refusal={refusal:?})"
    );
    assert!(
        !syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
        "a value-guarded predicate assert_eq! in a module no build compiles is not admitted"
    );
    Ok(())
}

/// #14537 review: the retry skips the refused declaration's own edge, so a test
/// in an ungated child module of the gated `mod` still shares the bare
/// `assert!`'s admission. The inline shape was the only one covered before.
#[test]
fn a_predicate_assert_eq_in_an_ungated_child_module_of_a_gated_mod_is_admitted()
-> Result<(), String> {
    let lib = "#[cfg(feature = \"lang-python\")]\nmod python;\n";
    let python = "pub fn gate(value: u32) -> bool {\n    10 <= value\n}\n\nmod tests;\n";
    let tests = "use super::*;\n\n#[test]\nfn pins() {\n    assert_eq!(gate(10), true);\n}\n";
    let index = index(&[
        (LIB, lib),
        ("src/python.rs", python),
        ("src/python/tests.rs", tests),
    ]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    // The owner lives inside the gated module, so the gate is the only path to it.
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "gate" && function.file == Path::new("src/python.rs"))
        .ok_or("premise: `gate` is indexed from src/python.rs")?;
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(gate("))
        .ok_or("premise: the test's assert_eq! parses")?;
    let syntax = OwnerPinSyntax::default();
    let refusal = syntax.equality_assertion_refusal(&probe, Some(owner), test, &assertion, &index);
    assert!(
        refusal.is_none(),
        "a test in an ungated child module of the gated mod is admitted (refusal={refusal:?})"
    );
    assert!(
        syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
        "the shared-gate rule reaches a test composed through a nested `mod tests;`"
    );
    Ok(())
}

/// #14614: a vacuously-true `cfg_attr` that introduces the same unevaluable
/// feature `cfg` atom as a direct gate is admitted under the #14537 shared-gate
/// rule, not refused as an unreadable provably-off gate.
#[test]
fn a_predicate_assert_eq_in_a_cfg_attr_feature_gated_module_is_admitted_like_direct_cfg()
-> Result<(), String> {
    let lib = "#[cfg_attr(all(), cfg(feature = \"lang-python\"))]\nmod python;\n";
    let python = "pub fn gate(value: u32) -> bool {\n    10 <= value\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        assert_eq!(gate(10), true);\n    }\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "gate" && function.file == Path::new("src/python.rs"))
        .ok_or("premise: `gate` is indexed from src/python.rs")?;
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(gate("))
        .ok_or("premise: the test's assert_eq! parses")?;
    let syntax = OwnerPinSyntax::default();
    assert!(
        syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
        "cfg_attr(all(), cfg(feature)) module gates admit predicate assert_eq! like direct cfg"
    );
    Ok(())
}

/// #14537 repair: only an unevaluable `cfg` atom is admitted. A `cfg_attr`
/// that is always applied and always turns the module off
/// (`#[cfg_attr(all(), cfg(any()))]`) is a provably-off gate, so the
/// module-declaration refusal stays and the equality is not credited. This is
/// the shape that discriminates: a reader that only inspects `Meta::CfgMeta`
/// sees no `cfg` here and admits, while the availability reader refuses.
#[test]
fn a_predicate_assert_eq_in_a_cfg_attr_disabled_module_is_still_refused() -> Result<(), String> {
    let lib = "#[cfg_attr(all(), cfg(any()))]\nmod python;\n\npub fn gate(value: u32) -> bool {\n    10 <= value\n}\n";
    let python = "#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        assert_eq!(gate(10), true);\n    }\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = owner(&index, "gate");
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(gate("))
        .ok_or("premise: the test's assert_eq! parses")?;
    let syntax = OwnerPinSyntax::default();
    let refusal = syntax.equality_assertion_refusal(&probe, Some(owner), test, &assertion, &index);
    assert!(
        matches!(refusal, Some(AssertionRefusal::ModuleDeclaration { .. })),
        "a `cfg_attr(all(), cfg(any()))` module keeps the module-declaration refusal (refusal={refusal:?})"
    );
    assert!(
        !syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
        "a predicate assert_eq! in a module no build compiles is not admitted"
    );
    Ok(())
}

/// #14614: an unestablished outer `cfg_attr` condition stays refused even when
/// the introduced predicate looks like an admissible feature atom.
#[test]
fn a_predicate_assert_eq_in_a_cfg_attr_with_unestablished_outer_condition_is_refused()
-> Result<(), String> {
    let lib = "#[cfg_attr(unix, cfg(feature = \"lang-python\"))]\nmod python;\n";
    let python = "#[cfg(test)]\nmod tests {\n    use super::gate;\n\n    #[test]\n    fn pins() {\n        assert_eq!(gate(10), true);\n    }\n}\n\npub fn gate(value: u32) -> bool {\n    10 <= value\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "gate" && function.file == Path::new("src/python.rs"))
        .ok_or("premise: `gate` is indexed from src/python.rs")?;
    let probe = super::predicate_probe(owner, "10 <= value");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(gate("))
        .ok_or("premise: the test's assert_eq! parses")?;
    let syntax = OwnerPinSyntax::default();
    let refusal = syntax.equality_assertion_refusal(&probe, Some(owner), test, &assertion, &index);
    assert!(
        !syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
        "unestablished cfg_attr conditions do not inherit the direct-cfg admission (refusal={refusal:?})"
    );
    Ok(())
}

/// #14537 repair: the gated `mod` exception is only about build availability.
/// A dead `if false` branch and an `#[ignore]` test inside the same gated
/// module still refuse, so the new arm is exercised by all three shapes.
#[test]
fn a_gated_predicate_assert_eq_in_a_dead_branch_or_ignored_test_is_still_refused()
-> Result<(), String> {
    let lib = "#[cfg(feature = \"lang-python\")]\nmod python;\n";
    let python = "pub fn gate(value: u32) -> bool {\n    10 <= value\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        if false {\n            assert_eq!(gate(10), true);\n        }\n    }\n\n    #[test]\n    #[ignore]\n    fn ignored() {\n        assert_eq!(gate(10), true);\n    }\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "gate" && function.file == Path::new("src/python.rs"))
        .ok_or("premise: `gate` is indexed from src/python.rs")?;
    let probe = super::predicate_probe(owner, "10 <= value");
    let syntax = OwnerPinSyntax::default();
    for (name, expected) in [
        (
            "pins",
            "a dead `if false` branch refuses as ConditionalPath",
        ),
        ("ignored", "an `#[ignore]`d test refuses as TestAttribute"),
    ] {
        let test = index
            .tests()
            .iter()
            .find(|test| test.name == name)
            .ok_or_else(|| format!("premise: `{name}` is indexed"))?;
        let assertion = parser_oracles_for_function(&test.body, test.start_line)
            .unwrap_or_default()
            .into_iter()
            .find(|oracle| oracle.text.starts_with("assert_eq!(gate("))
            .ok_or_else(|| format!("premise: `{name}`'s assert_eq! parses"))?;
        let refusal =
            syntax.equality_assertion_refusal(&probe, Some(owner), test, &assertion, &index);
        // Assert the variant, not just `is_some()`: `ModuleDeclaration` is also
        // `Some`, so `is_some()` would pass whether the arm skipped the module
        // edge, skipped nothing, or skipped the whole provenance step.
        let matched = match name {
            "pins" => matches!(
                refusal,
                Some(AssertionRefusal::Syntax(
                    AssertionContextRefusal::ConditionalPath("an `if` branch")
                ))
            ),
            "ignored" => matches!(
                refusal,
                Some(AssertionRefusal::Syntax(
                    AssertionContextRefusal::TestAttribute(ref attr)
                )) if attr == "#[ignore]"
            ),
            _ => false,
        };
        assert!(matched, "{name}: {expected} (refusal={refusal:?})");
        assert!(
            !syntax.admits_equality_assertion(&probe, Some(owner), test, &assertion, &index, None),
            "{name}: a dead or ignored predicate assert_eq! is not admitted"
        );
    }
    Ok(())
}

/// #14537 repair: a retry after the shared Module edge still converts a
/// value-dependent early return into the analyzer-limit ValueGuard disclosure.
#[test]
fn a_gated_predicate_assert_eq_value_guard_is_an_analyzer_limit() -> Result<(), String> {
    let lib = "#[cfg(feature = \"lang-python\")]\nmod python;\n\npub fn gate(value: u32) -> u32 {\n    value\n}\n";
    let python = "#[cfg(test)]\nmod tests {\n    use crate::gate;\n\n    #[test]\n    fn pins() {\n        if gate(10) == 11 {\n            return;\n        }\n        assert_eq!(gate(10), 10);\n    }\n}\n";
    let index = index(&[(LIB, lib), ("src/python.rs", python)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "pins")
        .ok_or("premise: `pins` is indexed")?;
    let owner = owner(&index, "gate");
    let probe = super::predicate_probe(owner, "value");
    let assertion = parser_oracles_for_function(&test.body, test.start_line)
        .unwrap_or_default()
        .into_iter()
        .find(|oracle| oracle.text.starts_with("assert_eq!(gate(10), 10)"))
        .ok_or("premise: the test's assert_eq! parses")?;
    let refusal = OwnerPinSyntax::default().equality_assertion_refusal(
        &probe,
        Some(owner),
        test,
        &assertion,
        &index,
    );
    assert!(
        matches!(
            &refusal,
            Some(AssertionRefusal::ValueGuard { condition, subject, .. })
                if condition == "gate(10) == 11" && subject == "gate(10)"
        ),
        "the gated-mod retry must preserve the expected-value guard, not report a false gap (refusal={refusal:?})"
    );
    assert!(
        refusal
            .as_ref()
            .is_some_and(AssertionRefusal::is_analyzer_limit),
        "an expected-value guard is an analyzer limit, not a true false gap (refusal={refusal:?})"
    );
    Ok(())
}
