use super::{SliceLimit, observed_calls};
use rustpython_parser::{Parse, ast::Suite};

#[test]
fn separates_only_disjoint_fresh_receivers() -> Result<(), String> {
    let setup = "a = mod.Clock(1)\nb = mod.Clock(1)\nassert a.tick(2) == 3\n";
    for (tail, disjoint) in [
        ("assert b.latest() == []", true),
        ("alias = b\nassert [] == alias.latest()", true),
        ("assert a.latest() == [3]", false),
        ("alias = a\nassert alias.latest() == [3]", false),
        ("assert b.latest() == []\nassert a.latest() == [3]", false),
        ("b.tick(4)\nassert b.latest() == [5]", false),
        ("b.tick(4)\nc = mod.Clock(3)\nassert c.latest() == []", true),
        ("b = a\nassert b.latest() == [3]", false),
        ("escape(a)\nassert b.latest() == []", false),
        ("c = factory()\nassert c.latest() == []", false),
        ("read = a.latest\nassert b.latest() == []", false),
        ("if a.tick(0):\n    assert b.latest() == []", false),
        ("assert b.latest(1) == []", false),
        ("assert b.latest() == a.latest()", false),
        ("assert b.latest() == [], a.latest()", false),
        ("assert a.tick(4) == 5", false),
    ] {
        let body = Suite::parse(&format!("{setup}{tail}\n"), "<test>")
            .map_err(|error| error.to_string())?;
        assert_eq!(
            observed_calls(&body, &["mod.Clock".into()], "tick", "latest", true)
                == Some(SliceLimit::SeparateInstance),
            disjoint,
            "{tail}"
        );
    }
    Ok(())
}

#[test]
fn checks_what_the_slice_assertion_compares() -> Result<(), String> {
    let setup = "a = mod.Clock(1)\nb = mod.Clock(1)\nassert a.tick(2) == 3\n";
    for (body, builtin_len, limit) in [
        (
            "assert a.latest()",
            true,
            Some(SliceLimit::NoElementComparison),
        ),
        (
            "assert a.latest() is not None",
            true,
            Some(SliceLimit::NoElementComparison),
        ),
        (
            "assert None is not a.latest()",
            true,
            Some(SliceLimit::NoElementComparison),
        ),
        (
            "assert a.latest() == a.latest()",
            true,
            Some(SliceLimit::NoElementComparison),
        ),
        (
            "assert len(a.latest()) == 1",
            true,
            Some(SliceLimit::NoElementComparison),
        ),
        (
            "assert 1 != len(a.latest())",
            true,
            Some(SliceLimit::NoElementComparison),
        ),
        ("assert len(a.latest()) == 3", false, None),
        ("assert a.latest() == b.latest()", true, None),
        ("assert a.latest() and a.latest()[0] == 3", true, None),
        ("assert a.latest()\nassert a.latest() != [2]", true, None),
        ("assert other.latest() is not None", true, None),
    ] {
        let statements =
            Suite::parse(&format!("{setup}{body}\n"), "<test>").map_err(|e| e.to_string())?;
        assert_eq!(
            observed_calls(
                &statements,
                &["mod.Clock".into()],
                "tick",
                "latest",
                builtin_len
            ),
            limit,
            "{body}"
        );
    }
    Ok(())
}

const CLOCK: &str = "class Clock:\n    def __init__(self, hours):\n        self._seen = []\n    def tick(self, n):\n        self._seen.append(n)\n    def latest(self):\n        return self._seen[-1:]\n";
const TEST: &str = "from pkg.clock import Clock as Timer\n\ndef test_recorded():\n    a = Timer(1)\n    b = Timer(1)\n    a.tick(2)\n    assert b.latest() == []\n";

#[test]
fn requires_a_recognized_constructor_with_fresh_allocation() -> Result<(), String> {
    use super::super::super::owners_tests::{extract_owners, extract_tests};
    use super::super::super::related_tests::apply_class_facts;
    use std::path::Path;

    for (source, test, disjoint) in [
        (CLOCK.to_string(), TEST.to_string(), true),
        (
            CLOCK.to_string(),
            TEST.replace("pkg.clock", "pkg.unrelated"),
            false,
        ),
        (
            CLOCK.to_string(),
            TEST.replace("a.tick(2)", "b.tick(2)"),
            false,
        ),
        (
            format!("{CLOCK}    def __new__(cls, hours):\n        return singleton\n"),
            TEST.to_string(),
            false,
        ),
        (
            format!("{CLOCK}\nClock = factory\n"),
            TEST.to_string(),
            false,
        ),
        (
            CLOCK.to_string(),
            format!("{TEST}\nTimer.__new__ = singleton\n"),
            false,
        ),
        (
            CLOCK.to_string(),
            format!("{TEST}\nTimer = cached_factory\n"),
            false,
        ),
    ] {
        let mut owners = extract_owners(Path::new("pkg/clock.py"), &source);
        apply_class_facts(&mut owners);
        let owner = owners
            .iter()
            .find(|owner| owner.name == "tick")
            .ok_or("missing tick")?;
        let tests = extract_tests(Path::new("tests/test_clock.py"), &test);
        let [candidate] = tests.as_slice() else {
            return Err("missing test".into());
        };
        assert_eq!(
            super::slice_limit(candidate, owner, "latest", &source)
                == Some(SliceLimit::SeparateInstance),
            disjoint,
            "{source}\n{test}"
        );
    }
    Ok(())
}

/// #18609 review: only a read after the instance's own changed call observes
/// the write, so statement order decides the limit.
#[test]
fn only_reads_after_the_changed_call_observe_it() -> Result<(), String> {
    let setup = "a = mod.Clock(1)\nb = mod.Clock(1)\n";
    for (tail, limit) in [
        (
            "assert a.latest() == []\nassert a.tick(2) == 3\nassert b.latest() == []",
            Some(SliceLimit::SeparateInstance),
        ),
        (
            "assert a.latest() == []\nassert a.tick(2) == 3",
            Some(SliceLimit::ReadBeforeChange),
        ),
        // Paired control: the same-instance read moved after the call.
        (
            "assert a.tick(2) == 3\nassert a.latest() == [3]\nassert b.latest() == []",
            None,
        ),
        (
            "assert a.latest() == []\nassert a.tick(2) == 3\nassert a.latest() == [3]",
            None,
        ),
    ] {
        let body = Suite::parse(&format!("{setup}{tail}\n"), "<test>")
            .map_err(|error| error.to_string())?;
        assert_eq!(
            observed_calls(&body, &["mod.Clock".into()], "tick", "latest", true),
            limit,
            "{tail}"
        );
    }
    Ok(())
}
