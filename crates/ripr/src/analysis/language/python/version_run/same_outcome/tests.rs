#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #22273: same observable outcome on every strong call withholds boundary credit.

use crate::analysis::language::python::classify::{
    PythonNoBehaviorContext, classify_change_with_context,
};
use crate::analysis::language::python::module_value::ForeignWrites;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

fn finding_function(source: &str, old: &str, new: &str, tests: &str) -> Result<Finding, String> {
    let (file, test_file) = (Path::new("src/m.py"), Path::new("tests/test_m.py"));
    let at = source
        .lines()
        .position(|line| line.contains("EDIT"))
        .ok_or("the source must hold the edited line")?;
    let template = source.lines().nth(at).ok_or("the edited line")?;
    let (old_line, new_line) = (template.replace("EDIT", old), template.replace("EDIT", new));
    let source = source.replace("EDIT", new);
    let owners = extract_owners(file, &source);
    classify_change_with_context(
        file,
        at + 1,
        &new_line,
        Some(&old_line),
        &owners,
        &extract_tests(test_file, tests),
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..Default::default()
        },
        Some(&source),
    )
    .ok_or_else(|| format!("{old} -> {new} must produce a finding"))
}

fn finding_init(source: &str, old: &str, new: &str, tests: &str) -> Result<Finding, String> {
    finding_function(source, old, new, tests)
}

fn test_of(body: &str) -> String {
    let body: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!("from src.m import f\n\n\ndef test_f():\n{body}")
}

fn test_cap(body: &str) -> String {
    let body: String = body.lines().map(|line| format!("    {line}\n")).collect();
    format!("from src.m import Cap\n\n\ndef test_cap():\n{body}")
}

const CAP_NESTED: &str = "def f(ttl, strict=False):\n    if EDIT:\n        if strict:\n            raise ValueError(\"bad ttl\")\n    return ttl\n";

const CAP_LATER: &str = "def f(ttl):\n    if EDIT:\n        raise ValueError(\"bad ttl\")\n    if ttl < 1:\n        raise ValueError(\"bad ttl\")\n    return ttl\n";

const CAP_RETURN_ZERO: &str = "def f(t):\n    if EDIT:\n        return 0\n    return t\n";

const CAP_ELIF: &str = "def f(ttl, strict=False):\n    if strict:\n        pass\n    EDIT\n        raise ValueError(\"bad ttl\")\n    return ttl\n";

const CAP_EQ: &str = "def f(ttl):\n    if EDIT:\n        return 0\n    return ttl\n";

const CAP_LIM: &str = "LIM = 9\n\n\ndef f(ttl):\n    if EDIT:\n        raise ValueError(\"bad ttl\")\n    return ttl\n";

const CAP_STALE_LOCAL: &str =
    "def f(ttl):\n    n = abs(ttl)\n    if EDIT:\n        return 0\n    return ttl\n";

const CAP_STALE_ATTR: &str = "def f(ttl):\n    if EDIT:\n        return 0\n    return ttl\n";

const CAP_INIT_NESTED: &str = "class Cap:\n    def __init__(self, ttl, strict=False):\n        if EDIT:\n            if strict:\n                raise ValueError(\"bad ttl\")\n        self.ttl = ttl\n";

const CAP_INIT_LATER: &str = "class Cap:\n    def __init__(self, ttl):\n        if EDIT:\n            raise ValueError(\"bad ttl\")\n        if ttl < 1:\n            raise ValueError(\"bad ttl\")\n        self.ttl = ttl\n";

const CAP_INIT_EQ: &str = "class Cap:\n    def __init__(self, ttl):\n        if EDIT:\n            self.ttl = 0\n        else:\n            self.ttl = ttl\n";

const CAP_INIT_SELF: &str = "class Cap:\n    def __init__(self, ttl):\n        if EDIT:\n            self.flag = 1\n        else:\n            self.flag = 0\n";

const CAP_MSG: &str =
    "def f(n):\n    if EDIT:\n        raise ValueError(\"negative\")\n    return n\n";

const RAISES_ZERO: &str = "import pytest\nwith pytest.raises(ValueError, match=\"bad ttl\"):\n    f(-1, True)\nassert f(0) == 0\nassert f(5) == 5";

const RAISES_LATER: &str = "import pytest\nwith pytest.raises(ValueError, match=\"bad ttl\"):\n    f(-1)\nwith pytest.raises(ValueError, match=\"bad ttl\"):\n    f(0)\nassert f(5) == 5";

const RAISES_ELIF: &str = "import pytest\nwith pytest.raises(ValueError, match=\"bad ttl\"):\n    f(-1)\nassert f(0) == 0\nassert f(5) == 5";

#[test]
fn shape1_nested_guard_is_weakly_exposed_for_functions() -> Result<(), String> {
    assert_eq!(
        finding_function(CAP_NESTED, "ttl < 0", "ttl <= 0", &test_of(RAISES_ZERO))?.class,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn constructor_self_state_is_not_same_outcome_downgraded() -> Result<(), String> {
    let finding = finding_init(
        CAP_INIT_SELF,
        "ttl < 0",
        "ttl <= 0",
        &test_cap("assert Cap(0).flag == 0"),
    )?;
    let narrative = finding
        .evidence
        .iter()
        .chain(&finding.missing)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    if narrative.contains("Every strong related call gets the same result") {
        return Err(
            "version_run must return constructor self state so same_outcome does not falsely withhold boundary credit (#22273)"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn shape1_nested_guard_is_weakly_exposed_for_constructors() -> Result<(), String> {
    assert_eq!(
        finding_init(
            CAP_INIT_NESTED,
            "ttl < 0",
            "ttl <= 0",
            &test_cap(
                "import pytest\nwith pytest.raises(ValueError, match=\"bad ttl\"):\n    Cap(-1, True)\nassert Cap(0)\nassert Cap(5)",
            ),
        )?
        .class,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn shape1_separating_input_stays_exposed() -> Result<(), String> {
    let tests = test_of(
        "import pytest\nwith pytest.raises(ValueError, match=\"bad ttl\"):\n    f(0, True)\nassert f(5) == 5",
    );
    assert_eq!(
        finding_function(CAP_NESTED, "ttl < 0", "ttl <= 0", &tests)?.class,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn shape2_later_check_is_weakly_exposed() -> Result<(), String> {
    assert_eq!(
        finding_function(CAP_LATER, "ttl < 0", "ttl <= 0", &test_of(RAISES_LATER))?.class,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        finding_init(
            CAP_INIT_LATER,
            "ttl < 0",
            "ttl <= 0",
            &test_cap(
                "import pytest\nwith pytest.raises(ValueError, match=\"bad ttl\"):\n    Cap(-1)\nwith pytest.raises(ValueError, match=\"bad ttl\"):\n    Cap(0)\nCap(5)",
            ),
        )?
        .class,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn shape3_elif_to_if_is_weakly_exposed() -> Result<(), String> {
    assert_eq!(
        finding_function(
            CAP_ELIF,
            "elif ttl < 0:",
            "if ttl < 0:",
            &test_of(RAISES_ELIF)
        )?
        .class,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn shape4_equality_to_ordering_is_weakly_exposed_when_tests_agree() -> Result<(), String> {
    let tests = test_of("assert f(1) == 0\nassert f(2) == 2");
    for (old, new) in [("ttl == 1", "ttl > 0"), ("ttl == 1", "ttl <= 1")] {
        assert_eq!(
            finding_function(CAP_EQ, old, new, &tests)?.class,
            ExposureClass::WeaklyExposed,
            "{old} -> {new}"
        );
    }
    let cap_tests = test_cap("assert Cap(0).ttl == 0\nassert Cap(2).ttl == 2");
    for (old, new) in [("ttl == 1", "ttl > 0"), ("ttl == 1", "ttl <= 1")] {
        assert_eq!(
            finding_init(CAP_INIT_EQ, old, new, &cap_tests)?.class,
            ExposureClass::WeaklyExposed,
            "Cap {old} -> {new}"
        );
    }
    Ok(())
}

#[test]
fn limit_return_zero_is_weakly_exposed_when_tests_agree() -> Result<(), String> {
    let tests = test_of("assert f(0) == 0\nassert f(5) == 5");
    assert_eq!(
        finding_function(CAP_RETURN_ZERO, "t < 0", "t <= 0", &tests)?.class,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn shape4_separating_boundary_stays_exposed() -> Result<(), String> {
    let tests =
        test_of("import pytest\nwith pytest.raises(ValueError):\n    f(0)\nassert f(2) == 2");
    assert_eq!(
        finding_function(CAP_EQ, "ttl == 1", "ttl > 0", &tests)?.class,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn patched_module_constant_does_not_falsely_downgrade() -> Result<(), String> {
    let tests = concat!(
        "import src.m as m\nm.LIM = 3\n\nfrom src.m import f\n\n\ndef test_f():\n",
        "    assert f(9) == 9\n",
    );
    assert_eq!(
        finding_function(CAP_LIM, "ttl < LIM", "ttl <= 9", tests)?.class,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn mixed_direct_and_forwarder_separating_stays_exposed() -> Result<(), String> {
    let core = "def f(ttl):\n    if ttl <= 0:\n        raise ValueError(\"bad\")\n    return ttl\n";
    let app = "from src.m import f\n\n\ndef run(ttl):\n    return f(ttl)\n";
    let test = concat!(
        "from src.m import f\nfrom app import run\nimport pytest\n\n\n",
        "def test_mixed():\n",
        "    assert f(5) == 5\n",
        "    with pytest.raises(ValueError):\n",
        "        f(-1)\n",
        "    assert run(0) == 0\n",
    );
    let line = 2;
    let files = [
        ("src/m.py", core),
        ("app.py", app),
        ("tests/test_mixed.py", test),
    ];
    let class = super::super::super::call_chain_tests::classify(
        &files,
        "src/m.py",
        line,
        "    if ttl < 0:",
        "    if ttl <= 0:",
    )?
    .class;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn shape5_module_constant_is_weakly_exposed() -> Result<(), String> {
    let tests = test_of(
        "import pytest\nwith pytest.raises(ValueError, match=\"bad ttl\"):\n    f(-1)\nassert f(10) == 10",
    );
    assert_eq!(
        finding_function(CAP_LIM, "ttl < LIM", "ttl <= 9", &tests)?.class,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn shape5_module_constant_separating_call_stays_exposed() -> Result<(), String> {
    let tests = test_of("assert f(9) == 9");
    assert_eq!(
        finding_function(CAP_LIM, "ttl < LIM", "ttl <= 9", &tests)?.class,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn separating_raise_from_return_stays_exposed() -> Result<(), String> {
    let tests = test_of("assert f(0) == 0");
    assert_eq!(
        finding_function(CAP_MSG, "n < 0", "n <= 0", &tests)?.class,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn shape5_stale_local_operand_is_weakly_exposed() -> Result<(), String> {
    let tests = test_of("assert f(1) == 0\nassert f(2) == 2");
    assert_eq!(
        finding_function(CAP_STALE_LOCAL, "n == 1", "ttl == 1", &tests)?.class,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn shape5_stale_attribute_operand_is_weakly_exposed() -> Result<(), String> {
    let other = "import cmath\n";
    let (file, test_file) = (Path::new("src/m.py"), Path::new("tests/test_m.py"));
    let source = CAP_STALE_ATTR.replace("def f(ttl):", "def f(ttl: complex):");
    let at = source
        .lines()
        .position(|line| line.contains("EDIT"))
        .ok_or("EDIT")?;
    let template = source.lines().nth(at).ok_or("line")?;
    let (old_line, new_line) = (
        template.replace("EDIT", "ttl.imag == 0"),
        template.replace("EDIT", "ttl == 0"),
    );
    let source = source.replace("EDIT", "ttl == 0");
    let mut owners = extract_owners(file, &source);
    let writes = ForeignWrites::scan(
        file,
        [(Path::new("src/other.py"), other)].into_iter(),
        false,
    );
    for module in owners.iter_mut().filter(|owner| owner.is_module_owner()) {
        module.foreign_writes = writes.clone();
    }
    let tests = test_of("assert f(1) == 0\nassert f(1j) == 1j");
    let class = classify_change_with_context(
        file,
        at + 1,
        &new_line,
        Some(&old_line),
        &owners,
        &extract_tests(test_file, &tests),
        PythonNoBehaviorContext {
            sole_line_replacement: true,
            ..Default::default()
        },
        Some(&source),
    )
    .ok_or("finding")?
    .class;
    assert_eq!(class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn plain_limit_without_shadow_stays_exposed() -> Result<(), String> {
    let source =
        "def f(ttl):\n    if EDIT:\n        raise ValueError(\"bad ttl\")\n    return ttl\n";
    let tests = test_of(
        "import pytest\nwith pytest.raises(ValueError, match=\"bad ttl\"):\n    f(0)\nassert f(5) == 5",
    );
    assert_eq!(
        finding_function(source, "ttl < 0", "ttl <= 0", &tests)?.class,
        ExposureClass::Exposed
    );
    Ok(())
}
