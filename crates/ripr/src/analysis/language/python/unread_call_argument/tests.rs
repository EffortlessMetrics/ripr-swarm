use super::*;
use crate::analysis::language::python::classify::{
    PythonNoBehaviorContext, classify_change_with_context,
};
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;

const CALC: &str = "class Calc:\n    def __init__(self, a=None, logs=None):\n        self.a = a\n        self.logs = logs or []\n\n\n";

/// The unread argument of the one line that reads `new` in `source`, whose
/// old text was `old`.
fn argument(source: &str, new: &str, old: &str) -> Result<Option<UnreadArgument>, String> {
    let (index, text) = source
        .lines()
        .enumerate()
        .find(|(_, text)| text.contains(new))
        .ok_or("the source must hold the changed line")?;
    let owners = extract_owners(Path::new("app/svc.py"), source);
    let owner = owners
        .iter()
        .filter(|owner| !owner.is_module_owner())
        .find(|owner| owner.start_line <= index + 1 && index < owner.end_line)
        .ok_or("the source must hold an owner around the changed line")?;
    Ok(UnreadArgument::of(
        source,
        owner,
        &owners,
        index + 1,
        Some(&text.replace(new, old)),
        false,
    ))
}

fn owner_calling(definitions: &str, call: &str, result: &str) -> String {
    format!(
        "{definitions}def total(n):\n    logs = [n]\n    if (n):\n        {call}\n    return {result}\n"
    )
}

#[test]
fn a_call_that_leaves_nothing_behind_is_read() -> Result<(), String> {
    let dataclass = "from dataclasses import dataclass, field\n\n\n@dataclass(frozen=True)\nclass Calc:\n    a: int\n    logs: list = field(default_factory=list)\n\n\n";
    let pure =
        "def note(value):\n    \"\"\"Doubled.\"\"\"\n    twice = value * 2\n    return twice\n\n\n";
    for (case, definitions, call, new, old) in [
        (
            "several lines",
            CALC,
            "c = Calc(\n            a=n,\n            logs=[n] * 3,\n        )",
            "[n] * 3",
            "[n] * 2",
        ),
        (
            "one line",
            CALC,
            "c = Calc(a=n, logs=[n] * 3)",
            "[n] * 3",
            "[n] * 2",
        ),
        (
            "no local",
            CALC,
            "Calc(a=n, logs=[n] * 3)",
            "[n] * 3",
            "[n] * 2",
        ),
        (
            "a dataclass",
            dataclass,
            "c = Calc(a=n, logs=[n] * 3)",
            "[n] * 3",
            "[n] * 2",
        ),
        ("a pure function", pure, "note(n * 3)", "n * 3", "n * 2"),
    ] {
        let source = owner_calling(definitions, call, "sum(logs) + n");
        let read = argument(&source, new, old)?;
        assert!(read.is_some(), "{case} must be read");
        assert_eq!(read.map(|read| read.numeric), Some(Vec::new()), "{case}");
    }
    // `n + 1` raises for a string where `n` did not.
    let source = owner_calling(
        "class Calc:\n    def __init__(self, a):\n        self.a = a\n",
        "c = Calc(a=n + 1)",
        "n",
    );
    let read = argument(&source, "a=n + 1", "a=n")?.ok_or("the sum must be read")?;
    assert_eq!(read.numeric, vec!["n"]);
    assert!(read.missing_summary("total").contains("`Calc(...)`"));
    Ok(())
}

/// No check can show the argument, so the finding names none and suggests no
/// test to strengthen.
#[test]
fn an_unread_argument_asks_for_no_check() -> Result<(), String> {
    let source = owner_calling(CALC, "c = Calc(a=n, logs=[n] * 3)", "sum(logs) + n");
    let (index, text) = source
        .lines()
        .enumerate()
        .find(|(_, text)| text.contains("[n] * 3"))
        .ok_or("the source must hold the changed line")?;
    let owners = extract_owners(Path::new("svc.py"), &source);
    let tests = extract_tests(
        Path::new("test_svc.py"),
        "import svc\n\n\ndef test_total():\n    assert svc.total(2) == 4\n",
    );
    let finding = classify_change_with_context(
        Path::new("svc.py"),
        index + 1,
        text,
        Some(&text.replace("[n] * 3", "[n] * 2")),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(&source),
    )
    .ok_or("the change must yield a finding")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        !finding
            .evidence
            .iter()
            .any(|item| item.starts_with("suggested_test_name: ")),
        "{:?}",
        finding.evidence
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("`Calc(...)`"))
    );
    Ok(())
}

#[test]
fn a_local_that_may_be_read_keeps_the_credit() -> Result<(), String> {
    for result in [
        "sum(c.logs)",
        "f\"{c.logs}\"",
        "(lambda: c)()",
        "locals()",
        "[c for _ in logs]",
    ] {
        let source = owner_calling(CALC, "c = Calc(a=n, logs=[n] * 3)", result);
        assert_eq!(argument(&source, "[n] * 3", "[n] * 2")?, None, "{result}");
    }
    Ok(())
}

#[test]
fn a_callee_with_an_effect_keeps_the_credit() -> Result<(), String> {
    for (case, definitions, call) in [
        (
            "mutates an argument",
            "def go(v, out):\n    out.append(v)\n",
            "go(n * 3, logs)",
        ),
        (
            "extends an argument",
            "def go(v, out):\n    out += [v]\n",
            "go(n * 3, logs)",
        ),
        (
            "stores in an argument",
            "def go(v, out):\n    out.v = v\n",
            "go(n * 3, logs)",
        ),
        (
            "writes module state",
            "S = {}\ndef go(v):\n    S[\"v\"] = v\n",
            "go(n * 3)",
        ),
        (
            "rebinds a global",
            "S = 0\ndef go(v):\n    global S\n    S = v\n",
            "go(n * 3)",
        ),
        (
            "raises",
            "def go(v):\n    if v > 5:\n        raise ValueError(v)\n",
            "go(n * 3)",
        ),
        ("divides", "def go(v):\n    return 1 / v\n", "go(n * 3)"),
        ("indexes", "def go(v):\n    return [1][v]\n", "go(n * 3)"),
        ("calls", "def go(v):\n    print(v)\n", "go(n * 3)"),
        (
            "may leave a name unbound",
            "def go(v):\n    if (v):\n        y = 1\n    return y\n",
            "go(n * 3)",
        ),
        (
            "raises after an early return",
            "def go(v, w):\n    if (v):\n        return 1\n    return w + 1\n",
            "go(n * 3, None)",
        ),
        (
            "is decorated",
            "@rec\ndef go(v):\n    return v\n",
            "go(n * 3)",
        ),
        (
            "is rebound",
            "def go(v):\n    return v\ngo = rec\n",
            "go(n * 3)",
        ),
        ("is not in the module", "", "go(n * 3)"),
        (
            "writes class state",
            "class Go:\n    def __init__(self, v):\n        Go.last = v\n",
            "Go(n * 3)",
        ),
        (
            "runs a setter",
            "class Go:\n    def __init__(self, v):\n        self.v = v\n    @property\n    def v(self):\n        return 1\n",
            "Go(n * 3)",
        ),
        (
            "stores through a descriptor",
            "class Go:\n    v = D()\n    def __init__(self, v):\n        self.v = v\n",
            "Go(n * 3)",
        ),
        (
            "has a base",
            "class Go(Base):\n    def __init__(self, v):\n        self.v = v\n",
            "Go(n * 3)",
        ),
        (
            "has a post-init",
            "from dataclasses import dataclass\n@dataclass\nclass Go:\n    v: int\n    def __post_init__(self):\n        S.append(self.v)\n",
            "Go(n * 3)",
        ),
    ] {
        let source = owner_calling(definitions, call, "n");
        assert_eq!(argument(&source, "n * 3", "n * 2")?, None, "{case}");
    }
    Ok(())
}

#[test]
fn an_edit_beyond_one_harmless_value_keeps_the_credit() -> Result<(), String> {
    for (case, new, old) in [
        ("a call in the argument", "a=f(n)", "a=n"),
        ("another keyword", "logs=n", "a=n"),
        ("another callee", "Calc(a=n", "Other(a=n"),
        ("an attribute only one version reads", "a=n.x", "a=n"),
        ("a spread", "*n", "n"),
    ] {
        let source = owner_calling(
            CALC,
            &format!(
                "c = {}",
                if case == "another callee" {
                    "Calc(a=n)".to_string()
                } else {
                    format!("Calc({new})")
                }
            ),
            "n",
        );
        assert_eq!(argument(&source, new, old)?, None, "{case}");
    }
    // `None + 1` raises where `n + 1` did not.
    let source = owner_calling("def go(v):\n    return v + 1\n", "go(None)", "n");
    assert_eq!(argument(&source, "go(None)", "go(n)")?, None);
    Ok(())
}

#[test]
fn an_imported_callee_is_read_from_its_one_source() -> Result<(), String> {
    let source = "from app import x\n\n\ndef total(n):\n    c = x.Calc(\n        a=n,\n        logs=[n] * 3,\n    )\n    return n\n";
    let file = PathBuf::from("app/svc.py");
    let owners = extract_owners(&file, source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "total")
        .ok_or("the owner must be read")?;
    let read = |callee: &str, granted: bool| {
        let sources = HashMap::from([
            (file.clone(), source.to_string()),
            (PathBuf::from("app/x.py"), callee.to_string()),
        ]);
        imported_callee_is_inert(
            source,
            owner,
            7,
            Some("        logs=[n] * 2,"),
            &sources,
            |_| granted.then(ForeignWrites::default),
        )
    };
    assert!(read(CALC, true));
    assert!(!read(CALC, false));
    assert!(!read(&CALC.replace("self.a = a", "S.append(logs)"), true));
    assert!(!read("Calc = print\n", true));
    Ok(())
}
