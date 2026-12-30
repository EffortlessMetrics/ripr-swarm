#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Finding-specific exception classes must distinguish the actual edited raise.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding, OracleKind, OracleStrength, StageState};
use std::path::Path;

type Check = Result<(), String>;

const SOURCE: &str = r"class EmptyError(Exception): pass
class TooLongError(Exception): pass

def parse(s):
    if not s:
        raise EmptyError()
    if len(s) > 10:
        raise TooLongError()
    return len(s)
";
const OLD: &str = "        raise EmptyError()";
const NEW: &str = "        raise TooLongError()";
const IMPORTS: &str = "import pytest\nfrom fx.core import parse, EmptyError, TooLongError\n";

fn test_source(expected: &str, argument: &str) -> String {
    format!(
        "{IMPORTS}\ndef test_variant():\n    with pytest.raises({expected}):\n        parse({argument})\n"
    )
}

fn classify(source: &str, tests: &str, old: &str, new: &str) -> Result<Finding, String> {
    classify_with_context(source, tests, Some(old), new, true)
}

fn classify_with_context(
    source: &str,
    tests: &str,
    old: Option<&str>,
    new: &str,
    sole: bool,
) -> Result<Finding, String> {
    let file = Path::new("src/fx/core.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_core.py"), tests);
    if !owners
        .iter()
        .any(|owner| owner.name == "parse" || owner.name == "checked")
        || tests.is_empty()
    {
        return Err("the fixture must extract its owner and at least one test".to_string());
    }
    let line = source
        .lines()
        .enumerate()
        .filter_map(|(index, text)| (text == new).then_some(index + 1))
        .last()
        .ok_or_else(|| "fixture has no changed raise line".to_string())?;
    classify_change_with_context(
        file,
        line,
        new,
        old,
        &owners,
        &tests,
        PythonNoBehaviorContext {
            sole_line_replacement: sole,
            module_import_unshadowed: true,
            pytest_import_unshadowed: true,
            imports_answered: true,
            ..PythonNoBehaviorContext::default()
        },
        Some(source),
    )
    .ok_or_else(|| "the changed raise must produce a finding".to_string())
}

fn assert_credited(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Yes);
    assert_eq!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_changed_exception_variant")
    );
    assert!(
        finding.observed_sink.as_deref().is_some_and(|sink| {
            sink.contains("pytest.raises(TooLongError)") && sink.contains("parse(")
        }),
        "the credited context must retain its own call: {finding:?}"
    );
    assert!(
        finding.evidence.iter().any(|evidence| {
            evidence.starts_with("exception_variant_read:")
                && evidence.contains("rejects `EmptyError` and accepts `TooLongError`")
        }),
        "{finding:?}"
    );
    assert!(
        finding
            .evidence
            .iter()
            .all(|evidence| !evidence.starts_with("suggested_repair_action:")),
        "an exact variant must not invite repair: {finding:?}"
    );
}

fn assert_no_credit(finding: &Finding) {
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert_ne!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_changed_exception_variant"),
        "{finding:?}"
    );
    assert!(
        finding
            .evidence
            .iter()
            .all(|evidence| !evidence.starts_with("exception_variant_read:")),
        "{finding:?}"
    );
}

#[test]
fn specific_exception_variant_credits_the_changed_raise() -> Check {
    for argument in ["'abcdefghijklmnop'", "'ééééééééééé'"] {
        let finding = classify(SOURCE, &test_source("TooLongError", argument), OLD, NEW)?;
        assert_credited(&finding);
        let row = finding
            .related_tests
            .first()
            .ok_or_else(|| "credited finding needs its related test".to_string())?;
        assert_eq!(row.oracle.as_deref(), Some("pytest.raises(TooLongError)"));
        assert_eq!(row.oracle_kind, OracleKind::ExactErrorVariant);
        assert_eq!(row.oracle_strength, OracleStrength::Strong);
    }
    // An unchanged literal message has no effect on the class discriminator.
    let source = SOURCE.replace(NEW, "        raise TooLongError('too long')");
    assert_credited(&classify(
        &source,
        &test_source("TooLongError", "'abcdefghijklmnop'"),
        "        raise EmptyError('too long')",
        "        raise TooLongError('too long')",
    )?);
    Ok(())
}

#[test]
fn specific_exception_variant_preserves_the_selected_context() -> Check {
    let target = "    with pytest.raises(TooLongError):\n        parse('abcdefghijklmnop')\n";
    let other = "    with pytest.raises(ValueError, match='other problem'):\n        raise ValueError('other problem')\n";
    for body in [
        format!("{target}{other}"),
        format!("    assert 2 + 3 == 5\n{target}{other}"),
        format!("{target}    assert 4 + 3 == 7\n"),
    ] {
        let tests = format!("{IMPORTS}\ndef test_variant():\n{body}");
        let finding = classify(SOURCE, &tests, OLD, NEW)?;
        assert_credited(&finding);
        assert_eq!(
            finding
                .related_tests
                .first()
                .and_then(|test| test.oracle.as_deref()),
            Some("pytest.raises(TooLongError)")
        );
        assert!(
            finding
                .observed_sink
                .as_deref()
                .is_some_and(|sink| !sink.contains("other problem")),
            "another context cannot donate its call: {finding:?}"
        );
    }
    // Each test row keeps its own grade even when another row credits the finding.
    let tests = format!(
        "{IMPORTS}\ndef test_variant():\n{target}\ndef test_broad():\n    with pytest.raises(Exception):\n        parse('abcdefghijklmnop')\n"
    );
    let finding = classify(SOURCE, &tests, OLD, NEW)?;
    assert_credited(&finding);
    let broad = finding
        .related_tests
        .iter()
        .find(|test| test.name == "test_broad")
        .ok_or_else(|| "the broad control needs its own row".to_string())?;
    assert_eq!(broad.oracle_kind, OracleKind::BroadError);
    assert_eq!(broad.oracle_strength, OracleStrength::Weak);
    Ok(())
}

#[test]
fn specific_exception_variant_credits_the_class_raised_before_the_edit() -> Check {
    let finding = classify(
        SOURCE,
        &test_source("EmptyError", "'abcdefghijklmnop'"),
        OLD,
        NEW,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(
        finding.evidence.iter().any(|evidence| {
            evidence.starts_with("exception_variant_read:")
                && evidence.contains("rejects `TooLongError` and accepts `EmptyError`")
        }),
        "{finding:?}"
    );
    // A raise the literal input does not reach is still not read.
    assert_no_credit(&classify(
        SOURCE,
        &test_source("EmptyError", "'abc'"),
        OLD,
        NEW,
    )?);
    Ok(())
}

#[test]
fn specific_exception_variant_declines_non_discriminating_types() -> Check {
    // `EmptyError`, the class raised before the edit, is a discriminator in
    // the other direction (passes before, fails after) and is credited.
    for expected in ["Exception", "(TooLongError, Exception)"] {
        assert_no_credit(&classify(
            SOURCE,
            &test_source(expected, "'abcdefghijklmnop'"),
            OLD,
            NEW,
        )?);
    }
    // pytest accepts subclasses: distinct names alone are not a discriminator.
    let subclass = SOURCE.replace(
        "class EmptyError(Exception): pass\nclass TooLongError(Exception): pass",
        "class TooLongError(Exception): pass\nclass EmptyError(TooLongError): pass",
    );
    assert_no_credit(&classify(
        &subclass,
        &test_source("TooLongError", "'abcdefghijklmnop'"),
        OLD,
        NEW,
    )?);
    for definition in [
        "class TooLongError(Exception, Other): pass",
        "class TooLongError(Exception, metaclass=Custom): pass",
        "@decorate\nclass TooLongError(Exception): pass",
        "class TooLongError(Exception):\n    def __new__(cls): return EmptyError()",
    ] {
        let source = SOURCE.replace("class TooLongError(Exception): pass", definition);
        assert_no_credit(&classify(
            &source,
            &test_source("TooLongError", "'abcdefghijklmnop'"),
            OLD,
            NEW,
        )?);
    }
    Ok(())
}

#[test]
fn specific_exception_variant_requires_changed_raise_activation() -> Check {
    // Eight code points occupy sixteen UTF-8 bytes but never enter len(s) > 10.
    for argument in ["''", "'short'", "'éééééééé'", "input_value"] {
        assert_no_credit(&classify(
            SOURCE,
            &test_source("TooLongError", argument),
            OLD,
            NEW,
        )?);
    }
    for before in [
        "    raise TooLongError()\n",
        "    return 0\n",
        r"    if s:
        raise TooLongError()
",
        r"    if not s:
        pass
    else:
        return 0
",
        "    unknown()\n",
    ] {
        let source = SOURCE.replace("def parse(s):\n", &format!("def parse(s):\n{before}"));
        assert_no_credit(&classify(
            &source,
            &test_source("TooLongError", "'abcdefghijklmnop'"),
            OLD,
            NEW,
        )?);
    }
    for body in [
        "    parse('short')\n    with pytest.raises(TooLongError):\n        other()\n",
        "    with pytest.raises(TooLongError):\n        other()\n    parse('abcdefghijklmnop')\n",
        "    with pytest.raises(TooLongError):\n        other()\n        parse('abcdefghijklmnop')\n",
        "    if enabled:\n        with pytest.raises(TooLongError):\n            parse('abcdefghijklmnop')\n",
        "    return\n    with pytest.raises(TooLongError):\n        parse('abcdefghijklmnop')\n",
        "    raise RuntimeError()\n    with pytest.raises(TooLongError):\n        parse('abcdefghijklmnop')\n",
        "    assert False\n    with pytest.raises(TooLongError):\n        parse('abcdefghijklmnop')\n",
        "    assert unknown_condition\n    with pytest.raises(TooLongError):\n        parse('abcdefghijklmnop')\n",
        "    with pytest.raises(ValueError, match='x'):\n        pass\n    with pytest.raises(TooLongError):\n        parse('abcdefghijklmnop')\n",
        "    with pytest.raises(ValueError, match='x'):\n        other()\n    with pytest.raises(TooLongError):\n        parse('abcdefghijklmnop')\n",
    ] {
        let tests =
            format!("{IMPORTS}\nfrom other_module import other\n\ndef test_variant():\n{body}");
        assert_no_credit(&classify(SOURCE, &tests, OLD, NEW)?);
    }
    Ok(())
}

#[test]
fn specific_exception_variant_requires_import_and_binding_identity() -> Check {
    let test = test_source("TooLongError", "'abcdefghijklmnop'");
    for imports in [
        "import pytest\nfrom fx.core import parse, EmptyError\nfrom foreign import TooLongError\n",
        "import pytest\nfrom foreign import parse\nfrom fx.core import EmptyError, TooLongError\n",
        "import pytest\nfrom fx import parse, EmptyError, TooLongError\n",
        "import pytest\nfrom fx.core import parse, EmptyError, TooLongError as Expected\n",
        "import fake as pytest\nfrom fx.core import parse, EmptyError, TooLongError\n",
        "import pytest\nfrom src.fx.core import parse\nfrom fx.core import TooLongError\n",
        "import pytest\nfrom fx.core import parse\nfrom src.fx.core import TooLongError\n",
    ] {
        let tests = test.replace(IMPORTS, imports);
        assert_no_credit(&classify(SOURCE, &tests, OLD, NEW)?);
    }
    for binding in [
        "TooLongError = Exception\n",
        "pytest.raises = fake\n",
        "parse = fake\n",
        "TooLongError.__new__ = fake\n",
        "EmptyError.__bases__ = (TooLongError,)\n",
        "import builtins\nbuiltins.len = constant_len\n",
        "import builtins\nbuiltins.Exception = fake\n",
        "def rewrite():\n    global TooLongError\n    TooLongError = Exception\n",
    ] {
        let tests = test.replace(
            "\ndef test_variant",
            &format!("\n{binding}\ndef test_variant"),
        );
        assert_no_credit(&classify(SOURCE, &tests, OLD, NEW)?);
    }
    for binding in [
        "    TooLongError = Exception\n",
        "    parse = fake\n",
        "    pytest = fake\n",
    ] {
        let tests = test.replace(
            "def test_variant():\n",
            &format!("def test_variant():\n{binding}"),
        );
        assert_no_credit(&classify(SOURCE, &tests, OLD, NEW)?);
    }
    for source in [
        format!("Exception = RuntimeError\n{SOURCE}"),
        format!("__builtins__ = custom_builtins\n{SOURCE}"),
        format!("len = lambda value: 0\n{SOURCE}"),
        format!("{SOURCE}\nTooLongError = EmptyError\n"),
        format!(
            "{SOURCE}\ndef rewrite():\n    global TooLongError\n    TooLongError = EmptyError\n"
        ),
        SOURCE.replace("def parse(s):", "def parse(s, TooLongError):"),
        SOURCE.replace("    return len(s)", "    return len(s)\n    len = other"),
        SOURCE.replace("    return len(s)", "    yield len(s)"),
    ] {
        assert_no_credit(&classify(&source, &test, OLD, NEW)?);
    }
    for tests in [
        test.replace("def test_variant", "@pytest.mark.skip\ndef test_variant"),
        test.replace("def test_variant():", "def test_variant(fixture):"),
        format!("{test}    yield 1\n"),
    ] {
        assert_no_credit(&classify(SOURCE, &tests, OLD, NEW)?);
    }
    // A relation may follow an owner reexport; this identity proof must not.
    let file = Path::new("src/fx/core.py");
    let mut owners = extract_owners(file, SOURCE);
    for owner in owners.iter_mut().filter(|owner| owner.name == "parse") {
        owner.reexport_modules.push("fx".to_string());
    }
    let mixed_imports = test.replace(
        IMPORTS,
        "import pytest\nfrom fx import parse\nfrom fx.core import EmptyError, TooLongError\n",
    );
    let tests = extract_tests(Path::new("tests/test_core.py"), &mixed_imports);
    let finding = classify_change_with_context(
        file,
        8,
        NEW,
        Some(OLD),
        &owners,
        &tests,
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            module_import_unshadowed: true,
            pytest_import_unshadowed: true,
            imports_answered: true,
            ..PythonNoBehaviorContext::default()
        },
        Some(SOURCE),
    )
    .ok_or_else(|| "the reexport control needs its changed-raise finding".to_string())?;
    assert!(
        !finding.related_tests.is_empty(),
        "the reexport relation must exist without variant credit: {finding:?}"
    );
    assert_no_credit(&finding);
    Ok(())
}

#[test]
fn specific_exception_variant_requires_a_type_only_single_line_edit() -> Check {
    let test = test_source("TooLongError", "'abcdefghijklmnop'");
    for (old, new) in [
        (
            "        raise TooLongError('old')",
            "        raise TooLongError('new')",
        ),
        (
            "        raise EmptyError(make())",
            "        raise TooLongError(make())",
        ),
        (
            "        raise EmptyError() from cause",
            "        raise TooLongError() from cause",
        ),
    ] {
        let source = SOURCE.replace(NEW, new);
        assert_no_credit(&classify(&source, &test, old, new)?);
    }
    assert_no_credit(&classify_with_context(SOURCE, &test, None, NEW, true)?);
    assert_no_credit(&classify_with_context(
        SOURCE,
        &test,
        Some(OLD),
        NEW,
        false,
    )?);
    assert_no_credit(&classify(
        SOURCE,
        &test,
        "\t\t\t\t\t\t\t\traise EmptyError()",
        NEW,
    )?);
    Ok(())
}

/// The variant rule reads none of these. Following the test with either line
/// does (#21437), and real pytest passes each on one side only.
#[test]
fn a_swap_this_rule_does_not_read_is_credited_by_following_the_test() -> Check {
    let test = test_source("TooLongError", "'abcdefghijklmnop'");
    let subclass = SOURCE.replace(
        "class TooLongError(Exception): pass",
        "class TooLongError(EmptyError): pass",
    );
    let alias = test
        .replace("TooLongError\n", "TooLongError as Expected\n")
        .replace("pytest.raises(TooLongError)", "pytest.raises(Expected)");
    let message = "        raise TooLongError('new')";
    let bare = "        raise TooLongError";
    let parent = "        raise LookupError(\"negative\")";
    let child = "        raise KeyError(\"negative\")";
    // The test's own `ValueError` is not the name it checks.
    let other_name = "import pytest\nfrom fx.core import checked\nValueError = TypeError\n\ndef test_negative():\n    with pytest.raises(TypeError):\n        checked(-1)\n";
    for (source, test, old, new) in [
        (subclass, test.clone(), OLD, NEW),
        (SOURCE.to_string(), alias, OLD, NEW),
        (
            SOURCE.replace(NEW, message),
            test.clone(),
            "        raise EmptyError('old')",
            message,
        ),
        (
            SOURCE.replace(NEW, bare),
            test,
            "        raise EmptyError",
            bare,
        ),
        (
            builtin_swap(child),
            builtin_test("", "KeyError"),
            parent,
            child,
        ),
        (
            builtin_swap(BUILTIN_NEW),
            other_name.to_string(),
            BUILTIN_OLD,
            BUILTIN_NEW,
        ),
    ] {
        let finding = classify(&source, &test, old, new)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
        assert_ne!(
            finding.alignment_reason.as_deref(),
            Some("strong_oracle_observes_changed_exception_variant")
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|sentence| sentence.contains("step by step")),
            "{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn specific_exception_variant_requires_verified_framework_import() -> Check {
    let file = Path::new("src/fx/core.py");
    let owners = extract_owners(file, SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_core.py"),
        &test_source("TooLongError", "'abcdefghijklmnop'"),
    );
    for pytest_import_unshadowed in [false, true] {
        let finding = classify_change_with_context(
            file,
            8,
            NEW,
            Some(OLD),
            &owners,
            &tests,
            PythonNoBehaviorContext {
                sole_line_replacement: true,
                module_import_unshadowed: true,
                pytest_import_unshadowed,
                ..PythonNoBehaviorContext::default()
            },
            Some(SOURCE),
        )
        .ok_or_else(|| "framework identity control needs its changed-raise finding".to_string())?;
        if pytest_import_unshadowed {
            assert_credited(&finding);
        } else {
            assert_no_credit(&finding);
        }
    }
    Ok(())
}

#[test]
fn specific_exception_variant_requires_verified_module_import() -> Check {
    let file = Path::new("src/fx/core.py");
    let owners = extract_owners(file, SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_core.py"),
        &test_source("TooLongError", "'abcdefghijklmnop'"),
    );
    for module_import_unshadowed in [false, true] {
        let finding = classify_change_with_context(
            file,
            8,
            NEW,
            Some(OLD),
            &owners,
            &tests,
            PythonNoBehaviorContext {
                sole_line_replacement: true,
                module_import_unshadowed,
                pytest_import_unshadowed: true,
                imports_answered: module_import_unshadowed,
                ..PythonNoBehaviorContext::default()
            },
            Some(SOURCE),
        )
        .ok_or_else(|| "module identity control needs its changed-raise finding".to_string())?;
        if module_import_unshadowed {
            assert_credited(&finding);
        } else {
            assert_no_credit(&finding);
        }
    }
    Ok(())
}

// #13622: an old-type exact assertion after a raised-type replacement is
// recorded as advisory evidence, never as a class change.
const STALE_PREFIX: &str = "stale_raised_type_pin: ";

fn stale_pins(finding: &Finding) -> Vec<&String> {
    finding
        .evidence
        .iter()
        .filter(|line| line.starts_with(STALE_PREFIX))
        .collect()
}

fn builtin_finding(old: &str, new: &str, body: &str) -> Result<Finding, String> {
    let source = format!(
        "def parse(s):\n    if len(s) > 10:\n        raise {new}(\"m\")\n    return len(s)\n"
    );
    let tests = format!("import pytest\nfrom fx.core import parse\n\ndef test_variant():\n{body}");
    classify_with_context(
        &source,
        &tests,
        Some(&format!("        raise {old}(\"m\")")),
        &format!("        raise {new}(\"m\")"),
        true,
    )
}

const RAISES_BODY: &str =
    "    with pytest.raises({T}, match=\"m\"):\n        parse('abcdefghijklmnop')\n";

#[test]
fn stale_builtin_raised_type_is_advisory_evidence_and_keeps_the_class() -> Check {
    // The issue's shape: ValueError("m") -> TypeError("m") under
    // `pytest.raises(ValueError, match="m")`.
    let stale = builtin_finding(
        "ValueError",
        "TypeError",
        &RAISES_BODY.replace("{T}", "ValueError"),
    )?;
    let pins = stale_pins(&stale);
    let expected = "stale_raised_type_pin: `pytest.raises(ValueError, match=\"m\")` pins the old raised type `ValueError`; the changed raise now raises `TypeError` (test_variant)";
    if pins != vec![expected] {
        return Err(format!(
            "expected exactly `{expected}`: {pins:?}\n{stale:?}"
        ));
    }
    // RIPR-SPEC-0238 example 14: the class is not touched by the advisory.
    let baseline = builtin_finding(
        "ValueError",
        "KeyError",
        &RAISES_BODY.replace("{T}", "ValueError"),
    )?;
    if stale.class != baseline.class || stale.class != ExposureClass::Exposed {
        return Err(format!(
            "the advisory must not change the class: {:?} vs {:?}",
            stale.class, baseline.class
        ));
    }
    Ok(())
}

#[test]
fn new_type_or_subclass_assertions_record_no_stale_pin() -> Check {
    let cases = [
        // `pytest.raises(New)` names the new type.
        ("ValueError", "TypeError", RAISES_BODY.replace("{T}", "TypeError")),
        // `excinfo.type is New` mentions the new type.
        (
            "ValueError",
            "TypeError",
            "    with pytest.raises(TypeError) as excinfo:\n        parse('abcdefghijklmnop')\n    assert excinfo.type is TypeError\n".to_string(),
        ),
        // KeyError is a builtin subclass of LookupError.
        ("LookupError", "KeyError", RAISES_BODY.replace("{T}", "LookupError")),
        // Another expected class fails open.
        ("ValueError", "TypeError", RAISES_BODY.replace("{T}", "Exception")),
        // An alias of the new class never resolves, so it fails open.
        ("IOError", "OSError", RAISES_BODY.replace("{T}", "IOError")),
    ];
    for (old, new, body) in cases {
        let finding = builtin_finding(old, new, &body)?;
        if !stale_pins(&finding).is_empty() {
            return Err(format!(
                "{old} -> {new} with {body:?} recorded a stale pin: {finding:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn user_class_subclass_records_no_stale_pin() -> Check {
    let source = |base: &str| {
        format!(
            "class EmptyError(Exception): pass\nclass TooLongError({base}): pass\n\ndef parse(s):\n    if len(s) > 10:\n        raise TooLongError(\"too long\")\n    return len(s)\n"
        )
    };
    let tests = format!(
        "{IMPORTS}\ndef test_variant():\n    with pytest.raises(EmptyError, match=\"too long\"):\n        parse('abcdefghijklmnop')\n"
    );
    let old = "        raise EmptyError(\"too long\")";
    let new = "        raise TooLongError(\"too long\")";
    // Unrelated sibling classes: the old-type assertion is stale.
    let sibling = classify(&source("Exception"), &tests, old, new)?;
    if stale_pins(&sibling).len() != 1 {
        return Err(format!(
            "sibling classes must record one stale pin: {sibling:?}"
        ));
    }
    // `TooLongError(EmptyError)`: `pytest.raises(EmptyError)` still passes.
    let subclass = classify(&source("EmptyError"), &tests, old, new)?;
    if !stale_pins(&subclass).is_empty() {
        return Err(format!("a subclass must record no stale pin: {subclass:?}"));
    }
    // An imported base cannot be resolved, so it fails open.
    let imported = classify(
        &format!("from elsewhere import Base\n{}", source("Base")),
        &tests,
        old,
        new,
    )?;
    if !stale_pins(&imported).is_empty() {
        return Err(format!("an unresolved base must fail open: {imported:?}"));
    }
    Ok(())
}

// #13622 review: shapes whose raised class may not be the constructor's, or
// whose expected name the test module rebinds, record no stale pin.
#[test]
fn unreadable_raise_or_class_shapes_record_no_stale_pin() -> Check {
    let raises = RAISES_BODY.replace("{T}", "ValueError");
    // An f-string over a plain name still names its class.
    let named = |old_args: &str, new_args: &str| {
        let source = format!(
            "def parse(s):\n    if len(s) > 10:\n        raise TypeError({new_args})\n    return len(s)\n"
        );
        let tests =
            format!("import pytest\nfrom fx.core import parse\n\ndef test_variant():\n{raises}");
        classify_with_context(
            &source,
            &tests,
            Some(&format!("        raise ValueError({old_args})")),
            &format!("        raise TypeError({new_args})"),
            true,
        )
    };
    let fstring = named("f\"m {s}\"", "f\"m {s}\"")?;
    if stale_pins(&fstring).len() != 1 {
        return Err(format!("an f-string over a name must pin: {fstring:?}"));
    }
    // An argument that can itself raise first (`1 / 0`, a call) fails open.
    for args in ["f\"m {1 / 0}\"", "str(s)", "\"m\", code=1", "**s"] {
        let finding = named(args, args)?;
        if !stale_pins(&finding).is_empty() {
            return Err(format!("`{args}` must fail open: {finding:?}"));
        }
    }
    // A cause is evaluated first and fails open.
    let caused = classify_with_context(
        "def parse(s):\n    if len(s) > 10:\n        raise TypeError(\"m\") from s\n    return len(s)\n",
        &format!("import pytest\nfrom fx.core import parse\n\ndef test_variant():\n{raises}"),
        Some("        raise ValueError(\"m\") from s"),
        "        raise TypeError(\"m\") from s",
        true,
    )?;
    if !stale_pins(&caused).is_empty() {
        return Err(format!("a raise with a cause must fail open: {caused:?}"));
    }
    // `OSError(errno, ...)` constructs the errno's subclass and fails open.
    let errno = classify_with_context(
        "def parse(s):\n    if len(s) > 10:\n        raise OSError(2, \"m\")\n    return len(s)\n",
        "import pytest\nfrom fx.core import parse\n\ndef test_variant():\n    with pytest.raises(FileNotFoundError, match=\"m\"):\n        parse('abcdefghijklmnop')\n",
        Some("        raise FileNotFoundError(2, \"m\")"),
        "        raise OSError(2, \"m\")",
        true,
    )?;
    if !stale_pins(&errno).is_empty() {
        return Err(format!("an OSError raise must fail open: {errno:?}"));
    }
    // A constructor that validates its arguments (`UnicodeDecodeError` takes
    // five) may raise `TypeError` itself, and a production-local rebinding
    // (`TypeError = ValueError`) changes the class raised; both fail open.
    let typed_raises = RAISES_BODY.replace("{T}", "TypeError");
    for (source, old, new) in [
        (
            "def parse(s):\n    if len(s) > 10:\n        raise UnicodeDecodeError(\"m\")\n    return len(s)\n",
            "        raise TypeError(\"m\")",
            "        raise UnicodeDecodeError(\"m\")",
        ),
        (
            "def parse(s):\n    ValueError = TypeError\n    if len(s) > 10:\n        raise ValueError(\"m\")\n    return len(s)\n",
            "        raise TypeError(\"m\")",
            "        raise ValueError(\"m\")",
        ),
    ] {
        let tests = format!(
            "import pytest\nfrom fx.core import parse\n\ndef test_variant():\n{typed_raises}"
        );
        let finding = classify_with_context(source, &tests, Some(old), new, true)?;
        if !stale_pins(&finding).is_empty() {
            return Err(format!("{new:?} must fail open: {finding:?}"));
        }
    }
    // A test module that assigns the expected name fails open.
    let assigned = classify_with_context(
        "def parse(s):\n    if len(s) > 10:\n        raise TypeError(\"m\")\n    return len(s)\n",
        &format!(
            "import pytest\nfrom fx.core import parse\n\nValueError = Exception\n\ndef test_variant():\n{raises}"
        ),
        Some("        raise ValueError(\"m\")"),
        "        raise TypeError(\"m\")",
        true,
    )?;
    if !stale_pins(&assigned).is_empty() {
        return Err(format!(
            "an assigned expected name must fail open: {assigned:?}"
        ));
    }
    // A test module that rebinds the builtin name fails open.
    let rebound = classify_with_context(
        "def parse(s):\n    if len(s) > 10:\n        raise TypeError(\"m\")\n    return len(s)\n",
        &format!(
            "import pytest\nfrom builtins import TypeError as ValueError\nfrom fx.core import parse\n\ndef test_variant():\n{raises}"
        ),
        Some("        raise ValueError(\"m\")"),
        "        raise TypeError(\"m\")",
        true,
    )?;
    if !stale_pins(&rebound).is_empty() {
        return Err(format!(
            "a rebound expected name must fail open: {rebound:?}"
        ));
    }
    // A class overriding `__new__`, or with several bases, fails open.
    let tests = format!(
        "{IMPORTS}\ndef test_variant():\n    with pytest.raises(EmptyError, match=\"too long\"):\n        parse('abcdefghijklmnop')\n"
    );
    for class in [
        "class TooLongError(Exception):\n    def __new__(cls, message):\n        return EmptyError(message)\n",
        "class Mixin(Exception): pass\nclass TooLongError(Mixin, Exception): pass\n",
        "class TooLongError(Exception):\n    if True:\n        def __new__(cls, message):\n            return EmptyError(message)\n",
        "class TooLongError(Exception):\n    __new__ = staticmethod(lambda cls, message: EmptyError(message))\n",
        "def redirect(cls):\n    return EmptyError\n\n@redirect\nclass TooLongError(Exception): pass\n",
        "class TooLongError(Exception):\n    def __init__(self, message):\n        raise EmptyError(message)\n",
        "class Base(Exception):\n    def __init__(self, message):\n        raise EmptyError(message)\nclass TooLongError(Base): pass\n",
    ] {
        let source = format!(
            "class EmptyError(Exception): pass\n{class}\ndef parse(s):\n    if len(s) > 10:\n        raise TooLongError(\"too long\")\n    return len(s)\n"
        );
        let finding = classify(
            &source,
            &tests,
            "        raise EmptyError(\"too long\")",
            "        raise TooLongError(\"too long\")",
        )?;
        if !stale_pins(&finding).is_empty() {
            return Err(format!("{class:?} must fail open: {finding:?}"));
        }
    }
    Ok(())
}

// #13753: bare raises, the `expected_exception=` keyword and a tuple of the
// old class are read; dotted names and any other member are not.
fn shaped_finding(old_raise: &str, new_raise: &str, expected: &str) -> Result<Finding, String> {
    let source =
        format!("def parse(s):\n    if len(s) > 10:\n        {new_raise}\n    return len(s)\n");
    let body = format!(
        "    with pytest.raises({expected}, match=\"m\"):\n        parse('abcdefghijklmnop')\n"
    );
    let tests = format!("import pytest\nfrom fx.core import parse\n\ndef test_variant():\n{body}");
    classify_with_context(
        &source,
        &tests,
        Some(&format!("        {old_raise}")),
        &format!("        {new_raise}"),
        true,
    )
}

#[test]
fn keyword_and_tuple_old_class_expectations_record_one_stale_pin() -> Check {
    for expected in [
        "expected_exception=ValueError",
        "(ValueError, ValueError)",
        "expected_exception=(ValueError, ValueError)",
    ] {
        let finding = shaped_finding(
            "raise ValueError(\"m\")",
            "raise TypeError(\"m\")",
            expected,
        )?;
        if stale_pins(&finding).len() != 1 {
            return Err(format!("{expected} must pin once: {finding:?}"));
        }
        if finding.class != ExposureClass::Exposed {
            return Err(format!("{expected} changed the class: {finding:?}"));
        }
    }
    Ok(())
}

#[test]
fn keyword_and_tuple_expectations_that_can_see_the_new_type_record_no_pin() -> Check {
    for expected in [
        // The new type is asserted, alone or in a tuple.
        "expected_exception=TypeError",
        "(ValueError, TypeError)",
        "expected_exception=(TypeError, ValueError)",
        // Another member than the old class, even a broad one.
        "(ValueError, Exception)",
        "Exception",
        "expected_exception=Exception",
        // A dotted spelling is not the old class.
        "builtins.ValueError",
        "(ValueError, builtins.ValueError)",
        "expected_exception=builtins.ValueError",
        // Positional and keyword together, an empty tuple and a starred member.
        "ValueError, expected_exception=ValueError",
        "()",
        "(*errors,)",
    ] {
        let finding = shaped_finding(
            "raise ValueError(\"m\")",
            "raise TypeError(\"m\")",
            expected,
        )?;
        if !stale_pins(&finding).is_empty() {
            return Err(format!("{expected} must record no pin: {finding:?}"));
        }
    }
    // The new class a subclass of the old one: the tuple still passes.
    let subclass = shaped_finding(
        "raise LookupError(\"m\")",
        "raise KeyError(\"m\")",
        "(LookupError, LookupError)",
    )?;
    if !stale_pins(&subclass).is_empty() {
        return Err(format!("a subclass raise must record no pin: {subclass:?}"));
    }
    Ok(())
}

#[test]
fn bare_raises_of_resolvable_classes_record_a_pin() -> Check {
    let bare = shaped_finding("raise ValueError", "raise TypeError", "ValueError")?;
    if stale_pins(&bare).len() != 1 {
        return Err(format!("a bare raise must pin once: {bare:?}"));
    }
    // A bare raise of a subclass, of a constructor-checked class, and of a
    // name that is not a resolvable class record nothing.
    for (old, new, expected) in [
        ("raise LookupError", "raise KeyError", "LookupError"),
        ("raise TypeError", "raise OSError", "TypeError"),
        ("raise ValueError", "raise error", "ValueError"),
        ("raise ValueError", "raise TypeError", "TypeError"),
    ] {
        let finding = shaped_finding(old, new, expected)?;
        if !stale_pins(&finding).is_empty() {
            return Err(format!("{old} -> {new} must record no pin: {finding:?}"));
        }
    }
    Ok(())
}

#[test]
fn dotted_raises_record_no_pin() -> Check {
    // `mod.Exc` could alias an ancestor of the other class, so it is not read,
    // whether the dotted name is the old or the new raise and however the
    // test spells it.
    for (old, new, expected) in [
        ("raise mod.Exc(\"m\")", "raise TypeError(\"m\")", "mod.Exc"),
        ("raise mod.Exc", "raise TypeError", "mod.Exc"),
        (
            "raise ValueError(\"m\")",
            "raise mod.Exc(\"m\")",
            "ValueError",
        ),
        ("raise ValueError", "raise mod.Exc", "ValueError"),
        ("raise mod.Old(\"m\")", "raise mod.New(\"m\")", "mod.Old"),
    ] {
        let finding = shaped_finding(old, new, expected)?;
        if !stale_pins(&finding).is_empty() {
            return Err(format!("{old} -> {new} must record no pin: {finding:?}"));
        }
    }
    Ok(())
}

// Builtin exception classes (#13869): the hierarchy is fixed, so a class-only
// context naming one of two disjoint builtins discriminates the swap.
const BUILTIN_SOURCE: &str = "def checked(total):\n    if total < 0:\n        raise ValueError(\"negative\")\n    return total\n";
const BUILTIN_OLD: &str = "        raise ValueError(\"negative\")";
const BUILTIN_NEW: &str = "        raise TypeError(\"negative\")";

fn builtin_test(imports: &str, expected: &str) -> String {
    format!(
        "import pytest\nfrom fx.core import checked\n{imports}\ndef test_negative():\n    with pytest.raises({expected}):\n        checked(-1)\n"
    )
}

/// The owner as it stands after the edit to `new`.
fn builtin_swap(new: &str) -> String {
    BUILTIN_SOURCE.replace(BUILTIN_OLD, new)
}

fn assert_builtin_credit(finding: &Finding, rejected: &str, accepted: &str) {
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert_eq!(
        finding.alignment_reason.as_deref(),
        Some("strong_oracle_observes_changed_exception_variant"),
        "{finding:?}"
    );
    let read = format!("rejects `{rejected}` and accepts `{accepted}`");
    assert!(
        finding
            .evidence
            .iter()
            .any(|evidence| evidence.starts_with("exception_variant_read:")
                && evidence.contains(&read)),
        "{finding:?}"
    );
    assert!(
        finding
            .evidence
            .iter()
            .all(|evidence| !evidence.starts_with("suggested_repair_action:")),
        "an exact builtin variant must not invite repair: {finding:?}"
    );
}

#[test]
fn a_builtin_exception_swap_is_credited_for_either_pinned_class() -> Check {
    let source = BUILTIN_SOURCE.replace(BUILTIN_OLD, BUILTIN_NEW);
    // The test updated with the diff pins the new class.
    let finding = classify(
        &source,
        &builtin_test("", "TypeError"),
        BUILTIN_OLD,
        BUILTIN_NEW,
    )?;
    assert_builtin_credit(&finding, "ValueError", "TypeError");
    // The test written before the diff pins the old class; it fails after.
    let finding = classify(
        &source,
        &builtin_test("", "ValueError"),
        BUILTIN_OLD,
        BUILTIN_NEW,
    )?;
    assert_builtin_credit(&finding, "TypeError", "ValueError");
    // Sibling builtins under one parent are disjoint too.
    let old = "        raise IndexError(\"negative\")";
    let new = "        raise KeyError(\"negative\")";
    let finding = classify(&builtin_swap(new), &builtin_test("", "KeyError"), old, new)?;
    assert_builtin_credit(&finding, "IndexError", "KeyError");
    Ok(())
}

#[test]
fn a_builtin_exception_swap_declines_classes_that_accept_both() -> Check {
    let source = BUILTIN_SOURCE.replace(BUILTIN_OLD, BUILTIN_NEW);
    for expected in [
        "Exception",
        "BaseException",
        "(ValueError, TypeError)",
        "LookupError",
    ] {
        assert_no_credit(&classify(
            &source,
            &builtin_test("", expected),
            BUILTIN_OLD,
            BUILTIN_NEW,
        )?);
    }
    // A parent and its subclass: `pytest.raises(LookupError)` accepts KeyError.
    for (old, new, expected) in [
        ("KeyError", "LookupError", "LookupError"),
        ("LookupError", "KeyError", "LookupError"),
        ("ZeroDivisionError", "ArithmeticError", "ArithmeticError"),
        ("NotImplementedError", "RuntimeError", "RuntimeError"),
    ] {
        let old_line = format!("        raise {old}(\"negative\")");
        let new_line = format!("        raise {new}(\"negative\")");
        assert_no_credit(&classify(
            &builtin_swap(&new_line),
            &builtin_test("", expected),
            &old_line,
            &new_line,
        )?);
    }
    // Unlisted builtins: an errno argument can make `OSError(...)` construct a
    // subclass, and the Unicode errors have a fixed constructor arity.
    for (old, new) in [
        ("OSError", "ValueError"),
        ("FileNotFoundError", "PermissionError"),
        ("UnicodeDecodeError", "ValueError"),
        ("StopIteration", "ValueError"),
    ] {
        let old_line = format!("        raise {old}(\"negative\")");
        let new_line = format!("        raise {new}(\"negative\")");
        assert_no_credit(&classify(
            &builtin_swap(&new_line),
            &builtin_test("", new),
            &old_line,
            &new_line,
        )?);
    }
    Ok(())
}

#[test]
fn a_builtin_exception_swap_requires_unshadowed_builtin_names() -> Check {
    let source = BUILTIN_SOURCE.replace(BUILTIN_OLD, BUILTIN_NEW);
    // The owner module rebinds the name.
    for prefix in [
        "TypeError = ValueError\n",
        "from errors import TypeError\n",
        "import builtins\nbuiltins.TypeError = ValueError\n",
        "from errors import *\n",
    ] {
        let shadowed = format!("{prefix}{source}");
        assert_no_credit(&classify(
            &shadowed,
            &builtin_test("", "TypeError"),
            BUILTIN_OLD,
            BUILTIN_NEW,
        )?);
    }
    // The test binds the name to something else.
    for imports in ["from errors import TypeError\n", "from errors import *\n"] {
        assert_no_credit(&classify(
            &source,
            &builtin_test(imports, "TypeError"),
            BUILTIN_OLD,
            BUILTIN_NEW,
        )?);
    }
    let rebinding = "import pytest\nfrom fx.core import checked\n\ndef test_negative():\n    TypeError = ValueError\n    with pytest.raises(TypeError):\n        checked(-1)\n";
    assert_no_credit(&classify(&source, rebinding, BUILTIN_OLD, BUILTIN_NEW)?);
    // One module-level binding in the test file shadows the builtin too.
    for binding in [
        "TypeError = Exception\n",
        "class TypeError(Exception):\n    pass\n",
        "if TypeError := Exception:\n    pass\n",
        "_ = [TypeError := Exception]\n",
    ] {
        let shadowed = format!(
            "import pytest\nfrom fx.core import checked\n{binding}\ndef test_negative():\n    with pytest.raises(TypeError):\n        checked(-1)\n"
        );
        assert_no_credit(&classify(&source, &shadowed, BUILTIN_OLD, BUILTIN_NEW)?);
    }
    // An input that does not reach the edited raise is not a discriminator.
    let unreached = "import pytest\nfrom fx.core import checked\n\ndef test_negative():\n    with pytest.raises(TypeError):\n        checked(1)\n";
    assert_no_credit(&classify(&source, unreached, BUILTIN_OLD, BUILTIN_NEW)?);
    Ok(())
}

/// The alias is additional stale evidence only with one resolvable binding
/// to the same defining module (#13753). An unreadable second expectation
/// still withholds the complete advisory.
#[test]
fn stale_aliased_expectation_requires_one_unmodified_import_of_the_old_class() -> Check {
    let new = "        raise TooLongError(\"m\")";
    let source = SOURCE.replace(NEW, new);
    let old = "        raise EmptyError(\"m\")";
    for (imports, prefix, expected, pinned) in [
        ("from fx.core import EmptyError as Old", "", "Old", true),
        (
            "from fx.core import EmptyError as Old",
            "",
            "expected_exception=Old",
            true,
        ),
        ("import fx.core as errors", "", "errors.EmptyError", true),
        (
            "from fx import core as errors",
            "",
            "errors.EmptyError",
            true,
        ),
        ("from other import EmptyError as Old", "", "Old", false),
        ("from fx.core import TooLongError as Old", "", "Old", false),
        (
            "from fx.core import EmptyError as Old\nOld = Exception",
            "",
            "Old",
            false,
        ),
        (
            "from fx.core import EmptyError as Old",
            "    Old = Exception\n",
            "Old",
            false,
        ),
        (
            "import other.core as errors",
            "",
            "errors.EmptyError",
            false,
        ),
        (
            "import fx.core as errors",
            "    errors.EmptyError = Exception\n",
            "errors.EmptyError",
            false,
        ),
        (
            "from fx.core import EmptyError as Old",
            "",
            "(Old, Exception)",
            false,
        ),
        (
            "import fx.core as errors",
            "",
            "errors.other.EmptyError",
            false,
        ),
    ] {
        let tests = format!(
            "import pytest\nfrom fx.core import parse, EmptyError\n{imports}\n\ndef test_variant():\n{prefix}    with pytest.raises(EmptyError, match=\"m\"):\n        parse('abcdefghijklmnop')\n    with pytest.raises({expected}, match=\"m\"):\n        parse('abcdefghijklmnopq')\n"
        );
        let finding = classify(&source, &tests, old, new)?;
        let pins = stale_pins(&finding);
        if pinned {
            assert_eq!(finding.class, ExposureClass::Exposed);
            assert_eq!(pins.len(), 2, "{tests}\n{finding:?}");
            assert!(
                pins.iter()
                    .any(|pin| pin.contains(&format!("raises({expected},")))
            );
        } else {
            assert!(pins.is_empty(), "{tests}\n{finding:?}");
        }
    }
    Ok(())
}

#[test]
fn raised_builtin_chain_reads_only_an_untouched_builtin_raise() {
    use super::exception_variant::raised_builtin_chain;
    // #19813: the changed raise's class and ancestors, for repair placement.
    let owner = "def clip(text, end):\n    if end < -1:\n        raise ValueError(f\"bad {end}\")\n    return text[:end]\n";
    assert_eq!(
        raised_builtin_chain("        raise ValueError(f\"bad {end}\")", owner),
        Some(
            ["ValueError", "Exception", "BaseException"]
                .map(String::from)
                .to_vec()
        )
    );
    // Not a raise, a dotted or local class, a rebound builtin, a star
    // import, or a constructor that may build another class: unknown.
    for (line, source) in [
        ("        return text[:end]", owner.to_string()),
        (
            "        raise errors.ValueError(\"bad\")",
            owner.replace(
                "raise ValueError(f\"bad {end}\")",
                "raise errors.ValueError(\"bad\")",
            ),
        ),
        (
            "        raise ClipError(\"bad\")",
            format!(
                "class ClipError(ValueError):\n    pass\n{}",
                owner.replace("ValueError(f\"bad {end}\")", "ClipError(\"bad\")")
            ),
        ),
        (
            "        raise ValueError(f\"bad {end}\")",
            format!("ValueError = KeyError\n{owner}"),
        ),
        (
            "        raise ValueError(f\"bad {end}\")",
            format!("from errors import *\n{owner}"),
        ),
        (
            "        raise ValueError(f\"bad {end}\")",
            owner.replace("(text, end)", "(text, end, ValueError=KeyError)"),
        ),
        (
            "        raise FileNotFoundError(\"bad\")",
            owner.replace("ValueError(f\"bad {end}\")", "FileNotFoundError(\"bad\")"),
        ),
    ] {
        assert_eq!(raised_builtin_chain(line, &source), None, "{source}");
    }
}
