#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A function at the top of the test file that ignores the changed argument
//! (#23368; RIPR-SPEC-0238).

use super::tests::class_of;
use crate::domain::ExposureClass;

const IMPORTS: &str = "import sys\nfrom types import SimpleNamespace\nfrom unittest.mock import Mock\nfrom lib import load";
const ON_FUNCTION: (&str, &str) = ("    return get(x)", "    return get(x + 1)");
const ON_OBJECT: (&str, &str) = ("    return c.get(x)", "    return c.get(x + 1)");
const FAKE: &str = "def fake(x):\n    return 5";
const INLINE: &str = "assert load(fake, 1) == 5";

fn with(change: (&str, &str), top: &str, body: &str) -> Result<ExposureClass, String> {
    let name = if change == ON_OBJECT { "c" } else { "get" };
    let source = format!("def load({name}, x):\n{}\n", change.1);
    class_of(&source, change, &format!("{IMPORTS}\n\n\n{top}"), body)
}

#[test]
fn a_function_of_the_test_file_that_ignores_the_argument_earns_no_credit() -> Result<(), String> {
    for (top, body) in [
        (FAKE, INLINE),
        ("fake = lambda x: 5", INLINE),
        ("def fake(*args, **options):\n    return 5", INLINE),
        (FAKE, "get = fake\nassert load(get, 1) == 5"),
    ] {
        assert_eq!(
            with(ON_FUNCTION, top, body)?,
            ExposureClass::WeaklyExposed,
            "{top}\n{body}"
        );
    }
    for body in [
        "assert load(SimpleNamespace(get=fake), 1) == 5",
        "c = Mock()\nc.get.side_effect = fake\nassert load(c, 1) == 5",
        "c = Mock()\nc.get = fake\nassert load(c, 1) == 5",
    ] {
        assert_eq!(
            with(ON_OBJECT, FAKE, body)?,
            ExposureClass::WeaklyExposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_function_of_the_test_file_that_may_read_the_argument_keeps_the_credit() -> Result<(), String> {
    for (top, body) in [
        ("def fake(x):\n    return x * 5", INLINE),
        ("fake = lambda x: x * 5", INLINE),
        (
            "seen = []\n\n\ndef fake(x):\n    seen.append(x)\n    return 5",
            "assert load(fake, 1) == 5\nassert seen == [1]",
        ),
        (
            "def fake(x):\n    return sys._getframe().f_locals[\"x\"] * 5",
            INLINE,
        ),
        // `x + 1` raises for a text.
        (FAKE, "assert load(fake, \"a\") == 5"),
    ] {
        assert_eq!(
            with(ON_FUNCTION, top, body)?,
            ExposureClass::Exposed,
            "{top}\n{body}"
        );
    }
    Ok(())
}

#[test]
fn a_function_of_the_test_file_that_may_be_replaced_keeps_the_credit() -> Result<(), String> {
    let other = "def other(x):\n    return x * 5";
    for (top, body) in [
        (format!("{FAKE}\n\n\n{other}\n\n\nfake = other"), INLINE),
        (
            format!("{FAKE}\n\n\n{other}\n\n\ndef swap():\n    global fake\n    fake = other"),
            "swap()\nassert load(fake, 1) == 5",
        ),
        (
            format!("{FAKE}\n\n\n{other}\n\n\nsetattr(sys.modules[__name__], \"fake\", other)"),
            INLINE,
        ),
        (
            format!("{other}\n\n\ndef wrap(function):\n    return other\n\n\n@wrap\n{FAKE}"),
            INLINE,
        ),
        (
            format!("{FAKE}\n\n\n{other}\n\n\nfake.__code__ = other.__code__"),
            INLINE,
        ),
        (
            format!("{FAKE}\n\n\n{other}"),
            "fake = other\nassert load(fake, 1) == 5",
        ),
    ] {
        assert_eq!(
            with(ON_FUNCTION, &top, body)?,
            ExposureClass::Exposed,
            "{top}\n{body}"
        );
    }
    Ok(())
}
