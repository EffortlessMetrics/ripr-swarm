#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A changed argument that the test's stand-in ignores (#23305;
//! RIPR-SPEC-0238).

use crate::analysis::language::python::classify::classify_change_with_source;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

/// The class of the line `new`, once `old`, of `source` when the test file
/// holds `head` and one test with `body`.
pub(super) fn class_of(
    source: &str,
    (old, new): (&str, &str),
    head: &str,
    body: &str,
) -> Result<ExposureClass, String> {
    let line = source
        .lines()
        .position(|text| text == new)
        .ok_or_else(|| format!("{new} is in the source"))?;
    let test = format!(
        "{head}\n\n\ndef test_a():\n    {}\n",
        body.replace('\n', "\n    ")
    );
    classify_change_with_source(
        Path::new("lib.py"),
        line + 1,
        new,
        Some(old),
        &extract_owners(Path::new("lib.py"), source),
        &extract_tests(Path::new("tests/test_lib.py"), &test),
        Some(source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

const MOCK: &str = "from unittest.mock import AsyncMock, MagicMock, Mock\nfrom types import SimpleNamespace\nfrom lib import load";
const ON_OBJECT: (&str, &str) = ("    return c.get(x)", "    return c.get(x + 1)");
const ON_FUNCTION: (&str, &str) = ("    return get(x)", "    return get(x + 1)");

fn on_object(body: &str) -> Result<ExposureClass, String> {
    let source = format!("def load(c, x):\n{}\n", ON_OBJECT.1);
    class_of(&source, ON_OBJECT, MOCK, body)
}

fn on_function(body: &str) -> Result<ExposureClass, String> {
    let source = format!("def load(get, x):\n{}\n", ON_FUNCTION.1);
    class_of(&source, ON_FUNCTION, MOCK, body)
}

#[test]
fn a_stand_in_that_ignores_the_argument_earns_no_credit() -> Result<(), String> {
    for body in [
        "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5",
        "c = MagicMock()\nc.get.return_value = 5\nassert load(c, x=1) == 5",
        "c = Mock(**{\"get.return_value\": 5})\nassert load(c, 1) == 5",
        "c = Mock()\nc.get = Mock(return_value=5)\nassert load(c, 1) == 5",
        "c = Mock()\nc.get.side_effect = [5]\nassert load(c, 1) == 5",
        "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5\nc.get.assert_called_once()",
        "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5\nc.put.assert_not_called()",
        "c = SimpleNamespace(get=lambda x: 5)\nassert load(c, 1) == 5",
    ] {
        assert_eq!(on_object(body)?, ExposureClass::WeaklyExposed, "{body}");
    }
    for body in [
        "assert load(lambda x: 5, 1) == 5",
        "assert load(Mock(return_value=5), 1) == 5",
        "def fake(x):\n    return 5\n\nassert load(fake, 1) == 5",
    ] {
        assert_eq!(on_function(body)?, ExposureClass::WeaklyExposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_test_that_may_read_the_argument_keeps_its_credit() -> Result<(), String> {
    for body in [
        "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5\nc.get.assert_called_once_with(1)",
        "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5\nassert c.mock_calls[0].args == (1,)",
        "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5\ncheck(c)",
        "c = Mock()\nc.get.side_effect = lambda x: x * 5\nassert load(c, 1) == 5",
        "c = Mock()\nc.get = {1: 5}.get\nassert load(c, 1) == 5",
        "c = Mock(wraps={1: 5})\nassert load(c, 1) == 5",
        "c = SimpleNamespace(get=lambda x: x * 5)\nassert load(c, 1) == 5",
        "assert load({1: 5}, 1) == 5",
        // The other call notices the change.
        "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5\nassert load({1: 9}, 1) == 9",
        // `x + 1` raises for a text, so only one version passes.
        "c = Mock()\nc.get.return_value = 5\nassert load(c, \"a\") == 5",
    ] {
        assert_eq!(on_object(body)?, ExposureClass::Exposed, "{body}");
    }
    for body in [
        "assert load(lambda x: x * 5, 1) == 5",
        "seen = []\nassert load(lambda x: seen.append(x) or 5, 1) == 5\nassert seen == [1]",
        "seen = []\n\ndef fake(x):\n    seen.append(x)\n    return 5\n\nassert load(fake, 1) == 5\nassert seen == [1]",
    ] {
        assert_eq!(on_function(body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn another_test_that_may_read_the_argument_keeps_the_credit() -> Result<(), String> {
    let blind = "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5";
    for (second, class) in [
        ("load(Mock(), 2)", ExposureClass::WeaklyExposed),
        (
            "c = Mock()\nload(c, 2)\nc.get.assert_called_once_with(2)",
            ExposureClass::Exposed,
        ),
        ("load(real(), 2)", ExposureClass::Exposed),
    ] {
        let head = format!(
            "{MOCK}\n\n\ndef test_b():\n    {}",
            second.replace('\n', "\n    ")
        );
        let source = format!("def load(c, x):\n{}\n", ON_OBJECT.1);
        assert_eq!(
            class_of(&source, ON_OBJECT, &head, blind)?,
            class,
            "{second}"
        );
    }
    Ok(())
}

#[test]
fn the_argument_may_pass_through_a_local_or_a_field() -> Result<(), String> {
    let test = "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5";
    let local = ("    key = x", "    key = x + 1");
    for (source, class) in [
        (
            "def load(c, x):\n    key = x + 1\n    return c.get(key)\n",
            ExposureClass::WeaklyExposed,
        ),
        // The result carries the local as well.
        (
            "def load(c, x):\n    key = x + 1\n    c.put(key)\n    return c.get(1) + key - 1\n",
            ExposureClass::Exposed,
        ),
    ] {
        assert_eq!(class_of(source, local, MOCK, test)?, class, "{source}");
    }

    let source = "class Store:\n    def __init__(self, c, n=1):\n        self.c = c\n\n    def load(self, x):\n        return self.c.get(x + 1)\n";
    let line = (
        "        return self.c.get(x)",
        "        return self.c.get(x + 1)",
    );
    let head = "from unittest.mock import Mock\nfrom lib import Store";
    for (body, class) in [
        (
            "c = Mock()\nc.get.return_value = 5\ns = Store(c)\nassert s.load(1) == 5",
            ExposureClass::WeaklyExposed,
        ),
        (
            "c = Mock()\nc.get.return_value = 5\ns = Store(n=2, c=c)\nassert s.load(1) == 5",
            ExposureClass::WeaklyExposed,
        ),
        (
            "c = Mock()\nc.get.return_value = 5\ns = Store(c)\ns.c = {1: 5}\nassert s.load(1) == 5",
            ExposureClass::Exposed,
        ),
        (
            "c = Mock()\nc.get.return_value = 5\ns = Store(c)\nassert s.load(1) == 5\ns.c.get.assert_called_with(1)",
            ExposureClass::Exposed,
        ),
        (
            "s = Store({1: 5})\nassert s.load(1) == 5",
            ExposureClass::Exposed,
        ),
    ] {
        assert_eq!(class_of(source, line, head, body)?, class, "{body}");
    }
    Ok(())
}

#[test]
fn a_changed_call_shape_keeps_the_credit() -> Result<(), String> {
    let test = "c = Mock()\nc.get.return_value = 5\nassert load(c, 1) == 5";
    for (old, new) in [
        ("    return c.take(x)", "    return c.get(x)"),
        // As long as the other name.
        ("    return c.put(x)", "    return c.get(x)"),
        ("    return c.get(x) + 1", "    return c.get(x)"),
        ("    return c.get(y)", "    return c.get(x)"),
    ] {
        let source = format!("def load(c, x):\n{new}\n");
        assert_eq!(
            class_of(&source, (old, new), MOCK, test)?,
            ExposureClass::Exposed,
            "{old}"
        );
    }
    // A lambda takes one argument, not two.
    let source = "def load(get, x):\n    return get(x, 2)\n";
    assert_eq!(
        class_of(
            source,
            ("    return get(x)", "    return get(x, 2)"),
            MOCK,
            "assert load(lambda x: 5, 1) == 5"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}
