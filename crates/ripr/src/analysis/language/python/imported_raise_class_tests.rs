#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A raised class swapped for an imported one is not an imported call to
//! follow (#15356). The edit reads as a weak error-path gap naming the new
//! class. No superclass context credits it as exposed, and a class-only
//! context naming the new class does only when the workspace shows that the
//! changed raise is the one place that can raise it.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding, StaticLimitKind};
use std::path::{Path, PathBuf};

type Check = Result<(), String>;

const SOURCE: &str = r#"from verlib.errors import InvalidVersion


def parse_release(text):
    parts = text.strip().split(".")
    if not all(part.isdigit() for part in parts):
        raise InvalidVersion(f"invalid version: {text!r}")
    return tuple(int(part) for part in parts)
"#;
const OLD: &str = r#"        raise ValueError(f"invalid version: {text!r}")"#;
const NEW: &str = r#"        raise InvalidVersion(f"invalid version: {text!r}")"#;

fn tests_with(expected: &str) -> String {
    format!(
        "import pytest\nfrom verlib.errors import InvalidVersion\nfrom verlib.version import parse_release\n\n\ndef test_rejects():\n    with pytest.raises({expected}):\n        parse_release(\"1.x\")\n"
    )
}

fn classify(source: &str, tests: &str, old: Option<&str>, new: &str) -> Result<Finding, String> {
    classify_in(source, tests, old, new, &[])
}

/// `workspace` lists extra workspace files that may shadow the owner's module.
fn classify_in(
    source: &str,
    tests: &str,
    old: Option<&str>,
    new: &str,
    workspace: &[&str],
) -> Result<Finding, String> {
    classify_with(source, tests, old, new, workspace, false)
}

/// `sole_site` is the workspace fact the diff pipeline computes with
/// `imported_raise_class_sole_site`. The imported class is read as a class
/// statement of its own (`imported_raise_class_distinct`), as `ERRORS` is.
fn classify_with(
    source: &str,
    tests: &str,
    old: Option<&str>,
    new: &str,
    workspace: &[&str],
    sole_site: bool,
) -> Result<Finding, String> {
    classify_facts(source, tests, old, new, workspace, sole_site, true)
}

/// `distinct` is the workspace fact the diff pipeline computes with
/// `imported_raise_class_distinct`.
fn classify_facts(
    source: &str,
    tests: &str,
    old: Option<&str>,
    new: &str,
    workspace: &[&str],
    sole_site: bool,
    distinct: bool,
) -> Result<Finding, String> {
    let file = Path::new("src/verlib/version.py");
    let mut owners = extract_owners(file, source);
    if !workspace.is_empty() {
        let files = workspace.iter().map(PathBuf::from).collect::<Vec<_>>();
        super::related_tests::apply_test_local_shadows(&mut owners, files.iter());
    }
    let tests = extract_tests(Path::new("tests/test_version.py"), tests);
    if !owners.iter().any(|owner| owner.name == "parse_release") || tests.is_empty() {
        return Err("the fixture must extract its owner and a test".to_string());
    }
    let line = source
        .lines()
        .position(|text| text == new)
        .map(|index| index + 1)
        .ok_or_else(|| "fixture has no changed line".to_string())?;
    classify_change_with_context(
        file,
        line,
        new,
        old,
        &owners,
        &tests,
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            module_import_unshadowed: true,
            pytest_import_unshadowed: true,
            imports_answered: true,
            imported_raise_class_sole_site: sole_site,
            imported_raise_class_distinct: distinct,
            ..PythonNoBehaviorContext::default()
        },
        Some(source),
    )
    .ok_or_else(|| "the changed raise must produce a finding".to_string())
}

fn assert_gap(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    assert_eq!(finding.static_limit_kind, None, "{finding:?}");
    assert!(
        finding
            .canonical_gap
            .as_ref()
            .is_some_and(|gap| gap.id.contains("invalidversion")),
        "the gap must name the new class: {finding:?}"
    );
}

fn assert_import_limit(label: &str, finding: &Finding) {
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MissingImportGraph),
        "{label}: {finding:?}"
    );
}

#[test]
fn imported_subclass_swap_reads_as_a_gap_not_an_import_limit() -> Check {
    assert_gap(&classify(
        SOURCE,
        &tests_with("ValueError"),
        Some(OLD),
        NEW,
    )?);
    Ok(())
}

#[test]
fn imported_subclass_swap_is_never_credited_exposed() -> Check {
    // The superclass context cannot tell the subclass from the old raise, and
    // a class-only context naming the new class is not read as exact either.
    for expected in ["ValueError", "Exception", "InvalidVersion"] {
        let finding = classify(SOURCE, &tests_with(expected), Some(OLD), NEW)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{expected}: {finding:?}"
        );
        assert_gap(&finding);
    }
    Ok(())
}

#[test]
fn imported_raise_swap_guard_declines_other_shapes() -> Check {
    let tests = tests_with("ValueError");
    // Different arguments are a message edit, not a type swap.
    let message = r#"        raise InvalidVersion(f"bad version: {text!r}")"#;
    let edited = SOURCE.replace(NEW, message);
    assert_import_limit("message", &classify(&edited, &tests, Some(OLD), message)?);
    // A `snake_case` factory may build any exception.
    let factory = r#"        raise invalid_version(f"invalid version: {text!r}")"#;
    let factory_source = SOURCE
        .replace(NEW, factory)
        .replace("import InvalidVersion", "import invalid_version");
    assert_import_limit(
        "factory",
        &classify(&factory_source, &tests, Some(OLD), factory)?,
    );
    // No previous line to compare, or a previous non-raise line.
    assert_import_limit("no_old", &classify(SOURCE, &tests, None, NEW)?);
    assert_import_limit(
        "non_raise",
        &classify(
            SOURCE,
            &tests,
            Some(r#"        return InvalidVersion(f"invalid version: {text!r}")"#),
            NEW,
        )?,
    );
    // The class is not imported by a plain `from M import Name`.
    let aliased = SOURCE.replace("import InvalidVersion", "import Other as InvalidVersion");
    assert_import_limit("aliased", &classify(&aliased, &tests, Some(OLD), NEW)?);
    // Another imported call on the line still needs the import graph: in the
    // arguments (the args guard) or in a `from` cause (`raised_type_name`
    // already refuses a cause).
    let with_quote = SOURCE.replace(
        "import InvalidVersion\n",
        "import InvalidVersion\nfrom verlib.text import quote\n",
    );
    for (old, new) in [
        (
            "        raise ValueError(quote(text))",
            "        raise InvalidVersion(quote(text))",
        ),
        (
            r#"        raise ValueError("bad") from quote(text)"#,
            r#"        raise InvalidVersion("bad") from quote(text)"#,
        ),
    ] {
        let source = with_quote.replace(NEW, new);
        assert_import_limit(new, &classify(&source, &tests, Some(old), new)?);
    }
    Ok(())
}

fn matching_tests(imports: &str, expected: &str) -> String {
    format!(
        "import pytest\n{imports}\n\ndef test_rejects():\n    with pytest.raises({expected}, match=\"invalid version\"):\n        parse_release(\"1.x\")\n"
    )
}

const IMPORT_RELEASE: &str = "from verlib.version import parse_release\n";

#[test]
fn match_pattern_on_a_base_class_does_not_credit_the_class_swap() -> Check {
    for expected in ["ValueError", "Exception", "(ValueError, InvalidVersion)"] {
        let tests = matching_tests(
            &format!("from verlib.errors import InvalidVersion\n{IMPORT_RELEASE}"),
            expected,
        );
        let finding = classify(SOURCE, &tests, Some(OLD), NEW)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{expected}: {finding:?}"
        );
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{expected}");
    }
    Ok(())
}

#[test]
fn match_pattern_naming_the_new_imported_class_stays_exposed() -> Check {
    let tests = matching_tests(
        &format!("from verlib.errors import InvalidVersion\n{IMPORT_RELEASE}"),
        "InvalidVersion",
    );
    let finding = classify(SOURCE, &tests, Some(OLD), NEW)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // The same name bound from another module is not the owner's class.
    let other = matching_tests(
        &format!("from verlib.other import InvalidVersion\n{IMPORT_RELEASE}"),
        "InvalidVersion",
    );
    let finding = classify(SOURCE, &other, Some(OLD), NEW)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // An aliased import of another class is not read either.
    let aliased = matching_tests(
        &format!("from verlib.errors import Other as InvalidVersion\n{IMPORT_RELEASE}"),
        "InvalidVersion",
    );
    let finding = classify(SOURCE, &aliased, Some(OLD), NEW)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn match_pattern_on_the_old_builtin_does_not_credit_a_builtin_swap() -> Check {
    let source = "def parse_release(text):\n    parts = text.strip().split(\".\")\n    if not all(part.isdigit() for part in parts):\n        raise KeyError(\"invalid version\")\n    return tuple(int(part) for part in parts)\n";
    let old = "        raise ValueError(\"invalid version\")";
    let new = "        raise KeyError(\"invalid version\")";
    // An old-class expectation (`ValueError`) fails against the unrelated
    // `KeyError`, which the edit does notice; only base classes pass both.
    for expected in ["Exception", "LookupError"] {
        let tests = matching_tests(IMPORT_RELEASE, expected);
        let finding = classify(source, &tests, Some(old), new)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{expected}: {finding:?}"
        );
    }
    let tests = matching_tests(IMPORT_RELEASE, "KeyError");
    let finding = classify(source, &tests, Some(old), new)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn match_pattern_on_a_base_class_does_not_credit_a_local_subclass_swap() -> Check {
    let source = "class InvalidVersion(ValueError):\n    pass\n\n\ndef parse_release(text):\n    parts = text.strip().split(\".\")\n    if not all(part.isdigit() for part in parts):\n        raise InvalidVersion(\"invalid version\")\n    return tuple(int(part) for part in parts)\n";
    let old = "        raise ValueError(\"invalid version\")";
    let new = "        raise InvalidVersion(\"invalid version\")";
    let imports = "from verlib.version import InvalidVersion, parse_release\n".to_string();
    let finding = classify(
        source,
        &matching_tests(&imports, "ValueError"),
        Some(old),
        new,
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    let finding = classify(
        source,
        &matching_tests(&imports, "InvalidVersion"),
        Some(old),
        new,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

const BUILTIN_SOURCE: &str = "def parse_release(text):\n    parts = text.strip().split(\".\")\n    if not all(part.isdigit() for part in parts):\n        raise LookupError(\"invalid version\")\n    return tuple(int(part) for part in parts)\n";

#[test]
fn an_assertion_on_a_class_the_old_class_derives_from_never_credits_the_swap() -> Check {
    // `pytest.raises(New, match=..)` passes before and after when the old
    // class is `New` or one of its subclasses.
    let old = "        raise KeyError(\"invalid version\")";
    let new = "        raise LookupError(\"invalid version\")";
    let finding = classify(
        BUILTIN_SOURCE,
        &matching_tests(IMPORT_RELEASE, "LookupError"),
        Some(old),
        new,
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    let exception = BUILTIN_SOURCE.replace("LookupError", "Exception");
    let finding = classify(
        &exception,
        &matching_tests(IMPORT_RELEASE, "Exception"),
        Some("        raise ValueError(\"invalid version\")"),
        "        raise Exception(\"invalid version\")",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // The unrelated direction is discriminating: ValueError is no LookupError.
    let finding = classify(
        BUILTIN_SOURCE,
        &matching_tests(IMPORT_RELEASE, "LookupError"),
        Some("        raise ValueError(\"invalid version\")"),
        new,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

const LOCAL_SOURCE: &str = "class Base(ValueError):\n    pass\n\n\nclass Child(Base):\n    pass\n\n\ndef parse_release(text):\n    parts = text.strip().split(\".\")\n    if not all(part.isdigit() for part in parts):\n        raise Base(\"invalid version\")\n    return tuple(int(part) for part in parts)\n";

#[test]
fn a_local_swap_to_an_ancestor_is_not_credited_by_the_ancestor_assertion() -> Check {
    let imports = "from verlib.version import Base, Child, parse_release\n";
    let old = "        raise Child(\"invalid version\")";
    let new = "        raise Base(\"invalid version\")";
    let finding = classify(
        LOCAL_SOURCE,
        &matching_tests(imports, "Base"),
        Some(old),
        new,
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // Swapping the other way (Base -> Child) is told apart by `Child`.
    let child = LOCAL_SOURCE.replace("raise Base(", "raise Child(");
    let finding = classify(
        &child,
        &matching_tests(imports, "Child"),
        Some("        raise Base(\"invalid version\")"),
        "        raise Child(\"invalid version\")",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn owner_module_resolution_refuses_shadowed_and_relative_imports() -> Check {
    let local = "from verlib.version import Child, parse_release\n";
    let source = LOCAL_SOURCE.replace("raise Base(", "raise Child(");
    let old = "        raise Base(\"invalid version\")";
    let new = "        raise Child(\"invalid version\")";
    let tests = matching_tests(local, "Child");
    let finding = classify(&source, &tests, Some(old), new)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "positive control: {finding:?}"
    );
    // A test-local `verlib` package answers the test's import instead.
    let finding = classify_in(
        &source,
        &tests,
        Some(old),
        new,
        &[
            "src/verlib/version.py",
            "tests/verlib/__init__.py",
            "tests/test_version.py",
        ],
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "shadowed: {finding:?}"
    );
    // Relative imports are stored resolved against their own file
    // (`src.verlib.errors` in the owner, `tests.errors` in the test), so the
    // same spelling in two packages never compares equal.
    let relative_owner = SOURCE.replace("from verlib.errors", "from .errors");
    let relative_test = matching_tests(
        &format!("from .errors import InvalidVersion\n{IMPORT_RELEASE}"),
        "InvalidVersion",
    );
    let finding = classify(&relative_owner, &relative_test, Some(OLD), NEW)?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "relative: {finding:?}"
    );
    Ok(())
}

#[test]
fn exact_class_credit_guards_name_bindings_in_the_test_module() -> Check {
    // Each binding makes the asserted name unprovable in the test module.
    let imports = format!("from verlib.errors import InvalidVersion\n{IMPORT_RELEASE}");
    for extra in [
        "InvalidVersion = ValueError\n",
        "class InvalidVersion(Exception):\n    pass\n",
    ] {
        let tests = matching_tests(&format!("{imports}{extra}"), "InvalidVersion");
        let finding = classify(SOURCE, &tests, Some(OLD), NEW)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{extra}: {finding:?}"
        );
    }
    // A builtin asserted next to a star import may be rebound by it.
    let old = "        raise ValueError(\"invalid version\")";
    let new = "        raise LookupError(\"invalid version\")";
    let star = matching_tests(
        &format!("from helpers import *\n{IMPORT_RELEASE}"),
        "LookupError",
    );
    let finding = classify(BUILTIN_SOURCE, &star, Some(old), new)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "star: {finding:?}");
    let plain = matching_tests(IMPORT_RELEASE, "LookupError");
    let finding = classify(BUILTIN_SOURCE, &plain, Some(old), new)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "control: {finding:?}"
    );
    // An old-class expectation is a discriminator only when the new class's
    // ancestry is readable; an imported base is not.
    let imported_base = "from elsewhere import Base\n\n\nclass Child(Base):\n    pass\n\n\ndef parse_release(text):\n    parts = text.strip().split(\".\")\n    if not all(part.isdigit() for part in parts):\n        raise Child(\"invalid version\")\n    return tuple(int(part) for part in parts)\n";
    let tests = matching_tests(IMPORT_RELEASE, "ValueError");
    let finding = classify(
        imported_base,
        &tests,
        Some("        raise ValueError(\"invalid version\")"),
        "        raise Child(\"invalid version\")",
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "imported base: {finding:?}"
    );
    Ok(())
}

#[test]
fn a_foreign_import_root_shadowed_by_a_test_local_package_is_refused() -> Check {
    let source = SOURCE.replace("verlib.errors", "otherpkg.errors");
    let tests = matching_tests(
        &format!("from otherpkg.errors import InvalidVersion\n{IMPORT_RELEASE}"),
        "InvalidVersion",
    );
    let finding = classify(&source, &tests, Some(OLD), NEW)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "control: {finding:?}"
    );
    let finding = classify_in(
        &source,
        &tests,
        Some(OLD),
        NEW,
        &[
            "src/verlib/version.py",
            "tests/otherpkg/__init__.py",
            "tests/test_version.py",
        ],
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "shadowed: {finding:?}"
    );
    Ok(())
}

#[test]
fn an_imported_name_spelling_a_builtin_is_not_the_builtin_class() -> Check {
    let source = "from compat import KeyError\n\n\ndef parse_release(text):\n    parts = text.strip().split(\".\")\n    if not all(part.isdigit() for part in parts):\n        raise KeyError(\"invalid version\")\n    return tuple(int(part) for part in parts)\n";
    let tests = matching_tests(
        &format!("from compat import KeyError\n{IMPORT_RELEASE}"),
        "KeyError",
    );
    let finding = classify(
        source,
        &tests,
        Some("        raise ValueError(\"invalid version\")"),
        "        raise KeyError(\"invalid version\")",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// The former residual: `InvalidVersion = ValueError` in the imported module
/// makes the asserted class the old one, so the exact context passes against
/// both raises. Only the workspace fact that the class is a class statement
/// of its own lets the exact context credit the swap.
#[test]
fn an_imported_class_not_known_to_be_its_own_class_credits_nothing() -> Check {
    let tests = matching_tests(
        &format!("from verlib.errors import InvalidVersion\n{IMPORT_RELEASE}"),
        "InvalidVersion",
    );
    let finding = classify_facts(SOURCE, &tests, Some(OLD), NEW, &[], false, false)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    // The gap says why the exact context is not credited, not that it is
    // missing.
    let text = format!("{finding:?}");
    assert!(
        text.contains("as a class of its own over builtin exceptions")
            && !text.contains("no strong related"),
        "{text}"
    );
    // Control: the same test with the fact reads exposed.
    let finding = classify_facts(SOURCE, &tests, Some(OLD), NEW, &[], false, true)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "control: {finding:?}"
    );
    Ok(())
}

#[test]
fn an_exact_context_that_does_not_run_the_owner_credits_nothing() -> Check {
    // A broad context runs the owner; the exact context in the same test pins
    // some other raise, so neither notices the swap (#15356 review).
    let imports =
        format!("import pytest\nfrom verlib.errors import InvalidVersion\n{IMPORT_RELEASE}");
    let unrelated = format!(
        "{imports}\n\ndef test_rejects():\n    with pytest.raises(Exception, match=\"invalid version\"):\n        parse_release(\"1.x\")\n    with pytest.raises(InvalidVersion, match=\"invalid version\"):\n        raise InvalidVersion(\"invalid version\")\n"
    );
    let finding = classify(SOURCE, &unrelated, Some(OLD), NEW)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // Control: the exact context runs the owner.
    let owner_run = format!(
        "{imports}\n\ndef test_rejects():\n    with pytest.raises(Exception, match=\"invalid version\"):\n        parse_release(\"1.x\")\n    with pytest.raises(InvalidVersion, match=\"invalid version\"):\n        parse_release(\"2.x\")\n"
    );
    let finding = classify(SOURCE, &owner_run, Some(OLD), NEW)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "control: {finding:?}"
    );
    Ok(())
}

#[test]
fn a_local_alias_of_a_raised_name_credits_nothing() -> Check {
    // `ValueError = InvalidVersion` in the owner makes both raises construct
    // the same class, so the exact assertion passes before and after.
    let aliased = SOURCE.replace(
        "    parts = text.strip()",
        "    ValueError = InvalidVersion\n    parts = text.strip()",
    );
    let tests = matching_tests(
        &format!("from verlib.errors import InvalidVersion\n{IMPORT_RELEASE}"),
        "InvalidVersion",
    );
    let finding = classify(&aliased, &tests, Some(OLD), NEW)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // A parameter spelling the new class is refused too.
    let parameter = SOURCE.replace(
        "def parse_release(text):",
        "def parse_release(text, InvalidVersion=ValueError):",
    );
    let finding = classify(&parameter, &tests, Some(OLD), NEW)?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "parameter: {finding:?}"
    );
    Ok(())
}

#[test]
fn narrowing_a_local_subclass_to_its_base_is_credited_by_the_subclass_assertion() -> Check {
    // `pytest.raises(InvalidVersion)` fails once the owner raises the base
    // `ValueError`, so it notices the narrowing (verdict corpus
    // py-raise-subclass-swap-subclass-control).
    let source = "class InvalidVersion(ValueError):\n    pass\n\n\ndef parse_release(text):\n    parts = text.strip().split(\".\")\n    if not all(part.isdigit() for part in parts):\n        raise ValueError(\"invalid version\")\n    return tuple(int(part) for part in parts)\n";
    let old = "        raise InvalidVersion(\"invalid version\")";
    let new = "        raise ValueError(\"invalid version\")";
    let imports = "from verlib.version import InvalidVersion, parse_release\n";
    let finding = classify(
        source,
        &matching_tests(imports, "InvalidVersion"),
        Some(old),
        new,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // The same name imported from another module is not the owner's class.
    let foreign =
        "from other.errors import InvalidVersion\nfrom verlib.version import parse_release\n";
    let finding = classify(
        source,
        &matching_tests(foreign, "InvalidVersion"),
        Some(old),
        new,
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "foreign: {finding:?}"
    );
    Ok(())
}

// #15356: a class-only context naming the new imported class is exact when
// the workspace scan found the changed raise to be the only place that can
// raise it, because no input can then make the context pass before the edit.

const ERRORS: &str = "class InvalidVersion(ValueError):\n    pass\n";

fn sole_site(tests: &str) -> Result<Finding, String> {
    classify_with(SOURCE, tests, Some(OLD), NEW, &[], true)
}

#[test]
fn class_only_context_on_the_sole_raise_site_of_an_imported_class_is_exposed() -> Check {
    let finding = sole_site(&tests_with("InvalidVersion"))?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert_eq!(finding.static_limit_kind, None, "{finding:?}");
    // Without the workspace fact the same test credits nothing.
    assert_gap(&classify(
        SOURCE,
        &tests_with("InvalidVersion"),
        Some(OLD),
        NEW,
    )?);
    Ok(())
}

#[test]
fn class_only_context_on_a_base_or_foreign_class_stays_a_gap() -> Check {
    // The old class and `Exception` accept the old raise as well.
    for expected in ["ValueError", "Exception", "(InvalidVersion, ValueError)"] {
        assert_gap(&sole_site(&tests_with(expected))?);
    }
    // The same spelling bound from another module, by an alias, or beside a
    // second binding is not the owner's class.
    for import in [
        "from other.errors import InvalidVersion",
        "from verlib.errors import Other as InvalidVersion",
        "from verlib.errors import InvalidVersion\nfrom other.errors import InvalidVersion",
        "from verlib.errors import *",
    ] {
        let tests = tests_with("InvalidVersion")
            .replace("from verlib.errors import InvalidVersion", import);
        assert_gap(&sole_site(&tests)?);
    }
    // A rebinding in the test module, a second use of the name in the test, a
    // context that does not call the owner directly, and a keyword on the
    // context are not read.
    for tests in [
        tests_with("InvalidVersion").replace(
            "\n\n\ndef test_rejects",
            "\nInvalidVersion = ValueError\n\n\ndef test_rejects",
        ),
        tests_with("InvalidVersion").replace(
            "    with pytest.raises",
            "    InvalidVersion.__init__ = None\n    with pytest.raises",
        ),
        tests_with("InvalidVersion").replace("parse_release(\"1.x\")", "run(parse_release)"),
        tests_with("InvalidVersion, check=bool"),
    ] {
        let finding = sole_site(&tests)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn class_only_credit_needs_the_changed_raise_to_be_the_owner_modules_only_use() -> Check {
    let tests = tests_with("InvalidVersion");
    // Another raise of the class in the owner module could satisfy the
    // context before the edit.
    let second = SOURCE.replace(
        "    parts = text.strip()",
        "    if not text:\n        raise InvalidVersion(\"empty\")\n    parts = text.strip()",
    );
    let finding = classify_with(&second, &tests, Some(OLD), NEW, &[], true)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "second: {finding:?}");
    // So could a helper that raises it, or a module-level rebinding.
    for extra in [
        "\n\ndef fail():\n    raise InvalidVersion(\"x\")\n",
        "\n\nInvalidVersion = ValueError\n",
    ] {
        let source = format!("{SOURCE}{extra}");
        let finding = classify_with(&source, &tests, Some(OLD), NEW, &[], true)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{extra}: {finding:?}"
        );
    }
    // A changed argument is a message edit as well; a decorated owner may
    // translate the exception.
    let finding = classify_with(
        SOURCE,
        &tests,
        Some(r#"        raise ValueError(f"bad version: {text!r}")"#),
        NEW,
        &[],
        true,
    )?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "message: {finding:?}"
    );
    let decorated = SOURCE.replace("def parse_release", "@guarded\ndef parse_release");
    let finding = classify_with(&decorated, &tests, Some(OLD), NEW, &[], true)?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "decorated: {finding:?}"
    );
    Ok(())
}

fn workspace_fact(files: &[(&str, &str)], admitted: bool) -> bool {
    let sources = files
        .iter()
        .map(|(file, text)| (PathBuf::from(file), (*text).to_string()))
        .collect::<std::collections::HashMap<_, _>>();
    let owner_file = Path::new("src/verlib/version.py");
    let owners = extract_owners(owner_file, SOURCE);
    let Some(owner) = owners.iter().find(|owner| owner.name == "parse_release") else {
        return false;
    };
    super::exception_variant::imported_raise_class_sole_site(
        NEW,
        owner_file,
        &owner.imports,
        &sources,
        |_| admitted.then(super::module_value::ForeignWrites::default),
    )
}

fn distinct_fact(files: &[(&str, &str)], admitted: bool) -> bool {
    let sources = files
        .iter()
        .map(|(file, text)| (PathBuf::from(file), (*text).to_string()))
        .collect::<std::collections::HashMap<_, _>>();
    let owner_file = Path::new("src/verlib/version.py");
    let owners = extract_owners(owner_file, SOURCE);
    let Some(owner) = owners.iter().find(|owner| owner.name == "parse_release") else {
        return false;
    };
    super::exception_variant::imported_raise_class_distinct(
        NEW,
        Some(OLD),
        owner_file,
        &owner.imports,
        &sources,
        |_| admitted.then(super::module_value::ForeignWrites::default),
    )
}

#[test]
fn distinct_fact_reads_a_class_statement_and_never_a_builtin_alias() {
    let version = ("src/verlib/version.py", SOURCE);
    let errors = ("src/verlib/errors.py", ERRORS);
    let shared = (
        "src/verlib/cli.py",
        "from verlib.errors import InvalidVersion\n\n\ndef fail():\n    raise InvalidVersion(\"x\")\n",
    );
    assert!(distinct_fact(&[version, errors], true));
    // Unlike the sole-site fact, other sources may raise the class, the
    // module may name it again, and the body is not read.
    assert!(distinct_fact(&[version, errors, shared], true));
    for errors in [
        "class InvalidVersion(ValueError):\n    pass\n\n\ndef fail():\n    raise InvalidVersion(\"x\")\n",
        "class InvalidVersion(ValueError):\n    def __str__(self):\n        return \"bad\"\n",
        "class VerlibError(Exception):\n    pass\n\n\nclass InvalidVersion(VerlibError, ValueError):\n    pass\n",
        "class InvalidVersion(OSError):\n    pass\n",
        "class InvalidVersion(FileNotFoundError):\n    pass\n",
        "class InvalidVersion(BaseException):\n    pass\n",
    ] {
        assert!(
            distinct_fact(&[version, ("src/verlib/errors.py", errors)], true),
            "{errors}"
        );
    }
    // The defining module must hold the unshadowed-import fact, and be one
    // source other than the owner.
    assert!(!distinct_fact(&[version, errors], false));
    assert!(!distinct_fact(&[version], true));
    assert!(!distinct_fact(
        &[version, errors, ("verlib/errors.py", ERRORS)],
        true
    ));
    // An alias of a builtin, a rebinding, a decorator, a metaclass, a base the
    // module cannot read, or a shadowed builtin base grant nothing.
    for errors in [
        "InvalidVersion = ValueError\n",
        "InvalidVersion = Exception\n",
        "from builtins import ValueError as InvalidVersion\n",
        "class InvalidVersion(ValueError):\n    pass\n\n\nInvalidVersion = ValueError\n",
        "class InvalidVersion(ValueError):\n    pass\n\n\ndef reset():\n    global InvalidVersion\n    InvalidVersion = ValueError\n",
        "@functools.cache\nclass InvalidVersion(ValueError):\n    pass\n",
        "class InvalidVersion(ValueError, metaclass=Meta):\n    pass\n",
        "from base import Base\n\n\nclass InvalidVersion(Base):\n    pass\n",
        "class VerlibError(Exception, metaclass=Meta):\n    pass\n\n\nclass InvalidVersion(VerlibError):\n    pass\n",
        "ValueError = KeyError\n\n\nclass InvalidVersion(ValueError):\n    pass\n",
        "class InvalidVersion:\n    pass\n",
        "globals()[\"InvalidVersion\"] = ValueError\n\n\nclass InvalidVersion(ValueError):\n    pass\n",
        // The old raise's name rebound to the new class (#17102 review).
        "import builtins\n\n\nclass InvalidVersion(OSError):\n    pass\n\n\nbuiltins.ValueError = InvalidVersion\n",
    ] {
        assert!(
            !distinct_fact(&[version, ("src/verlib/errors.py", errors)], true),
            "{errors}"
        );
    }
}

#[test]
fn sole_site_fact_reads_one_plain_class_named_by_no_other_production_source() {
    let version = ("src/verlib/version.py", SOURCE);
    let errors = ("src/verlib/errors.py", ERRORS);
    let test = (
        "tests/test_version.py",
        "from verlib.errors import InvalidVersion\n",
    );
    assert!(workspace_fact(&[version, errors, test], true));
    // The defining module must hold the unshadowed-import fact.
    assert!(!workspace_fact(&[version, errors, test], false));
    // No source, or two sources, for the imported module.
    assert!(!workspace_fact(&[version, test], true));
    assert!(!workspace_fact(
        &[version, errors, ("verlib/errors.py", ERRORS)],
        true
    ));
    // Another production source or a conftest names the class.
    for other in [
        (
            "src/verlib/cli.py",
            "from verlib.errors import InvalidVersion\n",
        ),
        (
            "tests/conftest.py",
            "from verlib.errors import InvalidVersion\n",
        ),
    ] {
        assert!(
            !workspace_fact(&[version, errors, other], true),
            "{other:?}"
        );
    }
    // The class is not plain, not defined once, raised by its own module, or
    // derives from a class the module cannot read.
    for errors in [
        "class InvalidVersion(ValueError):\n    def __init__(self, text):\n        super().__init__(text.upper())\n",
        "class InvalidVersion(ValueError):\n    pass\n\n\nclass InvalidVersion(KeyError):\n    pass\n",
        "class InvalidVersion(ValueError):\n    pass\n\n\ndef fail():\n    raise InvalidVersion(\"x\")\n",
        "from base import Base\n\n\nclass InvalidVersion(Base):\n    pass\n",
        "ValueError = KeyError\n\n\nclass InvalidVersion(ValueError):\n    pass\n",
        "class InvalidVersion(ValueError, metaclass=Meta):\n    pass\n",
        "InvalidVersion = ValueError\n",
    ] {
        assert!(
            !workspace_fact(&[version, ("src/verlib/errors.py", errors), test], true),
            "{errors}"
        );
    }
    // A docstring body and a direct `Exception` base are plain.
    for errors in [
        "class InvalidVersion(ValueError):\n    \"\"\"A bad version.\"\"\"\n",
        "class InvalidVersion(Exception):\n    pass\n",
    ] {
        assert!(
            workspace_fact(&[version, ("src/verlib/errors.py", errors), test], true),
            "{errors}"
        );
    }
}
