#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Other ways to write a stand-in that ignores the changed argument (#23350;
//! RIPR-SPEC-0238).

use super::tests::class_of;
use crate::domain::ExposureClass;

const HEAD: &str =
    "from unittest.mock import Mock\nfrom types import SimpleNamespace\nfrom lib import load";
const PLUS: (&str, &str) = ("    return c.get(x)", "    return c.get(x + 1)");
const MINUS: (&str, &str) = ("    return c.get(x)", "    return c.get(-x)");

fn on(change: (&str, &str), first: &str, body: &str) -> Result<ExposureClass, String> {
    let source = format!("DEFAULT = {{}}\n\n\ndef load(c, x):\n{first}{}\n", change.1);
    class_of(&source, change, HEAD, body)
}

#[test]
fn a_mock_under_a_type_or_a_second_name_earns_no_credit() -> Result<(), String> {
    for body in [
        "c: Mock = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5",
        "c = Mock()\ninner = c.get\ninner.return_value = 5\nassert load(c, 1) == 5",
        "c = Mock()\ninner = c.get\ninner.return_value = 5\nassert load(c, 1) == 5\ninner.assert_called_once()",
        "m = Mock()\nc = m\nc.get.return_value = 5\nassert load(m, 1) == 5",
        "def g(x):\n    return 5\n\nassert load(SimpleNamespace(get=g), 1) == 5",
        "def g(x):\n    return 5\n\nc = SimpleNamespace(get=g)\nassert load(c, 1) == 5",
        "g = Mock(return_value=5)\nc = SimpleNamespace(get=g)\nassert load(c, 1) == 5",
        "g = Mock(return_value=5)\nc = Mock()\nc.get = g\nassert load(c, 1) == 5",
    ] {
        assert_eq!(on(PLUS, "", body)?, ExposureClass::WeaklyExposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_second_name_that_reads_the_argument_keeps_the_credit() -> Result<(), String> {
    for body in [
        "c: Mock = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5\nc.get.assert_called_once_with(1)",
        "c = Mock()\ninner = c.get\ninner.return_value = 5\nassert load(c, 1) == 5\ninner.assert_called_once_with(1)",
        "c = Mock()\ninner = c.get\ninner.side_effect = lambda x: x * 5\nassert load(c, 1) == 5",
        "m = Mock()\nc = m\nm.get.return_value = 5\nassert load(m, 1) == 5\nc.get.assert_called_once_with(1)",
        "def g(x):\n    return x * 5\n\nassert load(SimpleNamespace(get=g), 1) == 5",
        "g = Mock(return_value=5)\nc = SimpleNamespace(get=g)\nassert load(c, 1) == 5\ng.assert_called_once_with(1)",
        "g = Mock(return_value=5)\nc = Mock()\nc.get = g\nassert load(c, 1) == 5\nassert g.call_args.args == (1,)",
        "g = Mock(return_value=5)\nc = SimpleNamespace(get=g)\nassert load(c, 1) == 5\nprint(g)",
        // A circle of names is not followed for ever.
        "c = Mock()\nd = Mock()\nc.get.side_effect = d\nd.side_effect = d\nassert load(c, 1) == 5",
    ] {
        assert_eq!(on(PLUS, "", body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_changed_sign_raises_only_for_what_is_no_number() -> Result<(), String> {
    let mock = "c = Mock()\nc.get.return_value = 5\nassert load(c, ";
    for (rest, class) in [
        ("1) == 5", ExposureClass::WeaklyExposed),
        ("\"a\") == 5", ExposureClass::Exposed),
        (
            "1) == 5\nc.get.assert_called_once_with(1)",
            ExposureClass::Exposed,
        ),
    ] {
        assert_eq!(on(MINUS, "", &format!("{mock}{rest}"))?, class, "{rest}");
    }
    Ok(())
}

#[test]
fn a_default_for_a_missing_object_leaves_the_stand_in() -> Result<(), String> {
    let mock = "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5";
    for (first, class) in [
        ("    c = c or DEFAULT\n", ExposureClass::WeaklyExposed),
        (
            "    if c is None:\n        c = DEFAULT\n",
            ExposureClass::WeaklyExposed,
        ),
        (
            "    c = DEFAULT if c is None else c\n",
            ExposureClass::WeaklyExposed,
        ),
        ("    c = DEFAULT\n", ExposureClass::Exposed),
        ("    c = c and DEFAULT\n", ExposureClass::Exposed),
        (
            "    if c is not None:\n        c = DEFAULT\n",
            ExposureClass::Exposed,
        ),
    ] {
        assert_eq!(on(PLUS, first, mock)?, class, "{first}");
    }
    // A false stand-in gives way to the default.
    let body = "class Stub:\n    def get(self, x):\n        return 5\n\n    def __len__(self):\n        return 0\n\nassert load(Stub(), 1) == 5";
    assert_eq!(
        on(PLUS, "    c = c or DEFAULT\n", body)?,
        ExposureClass::Exposed
    );
    Ok(())
}
