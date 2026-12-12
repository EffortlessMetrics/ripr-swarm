//! A method call on a receiver bound to another class is not an owner call,
//! so its arguments never place an input at the owner's changed boundary
//! (#11044). Each foreign shape has a control that calls the owner itself
//! with the same input and stays `exposed`.

use super::classify::classify_change_with_old;
use super::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

const SOURCE: &str = "class Eligible:
    def check(self, x):
        return x >= 3

    @staticmethod
    def allowed(x):
        return x >= 3


class Other:
    def check(self, x):
        return True

    @staticmethod
    def allowed(x):
        return True


class Sub(Eligible):
    pass
";

const IMPORTS: &str = "from src.elig import Eligible, Other, Sub\n";

fn class_of(line: usize, test_body: &str) -> Result<ExposureClass, String> {
    class_with_module(line, IMPORTS, test_body)
}

fn class_with_module(line: usize, module: &str, test_body: &str) -> Result<ExposureClass, String> {
    let file = Path::new("src/elig.py");
    let owners = extract_owners(file, SOURCE);
    let tests = extract_tests(
        Path::new("tests/test_elig.py"),
        &format!("{module}\n\ndef test_check():\n{test_body}"),
    );
    classify_change_with_old(
        file,
        line,
        "        return x >= 3",
        Some("        return x > 3"),
        &owners,
        &tests,
    )
    .map(|finding| finding.class)
    .ok_or_else(|| format!("line {line} must produce a finding"))
}

#[test]
fn another_class_receiver_donates_no_boundary_input() -> Result<(), String> {
    for (body, why) in [
        (
            "    assert Eligible().check(5) == True\n    assert Other().check(3) == True\n",
            "inline construction of another class",
        ),
        (
            "    other = Other()\n    assert Eligible().check(5) == True\n    assert other.check(3) == True\n",
            "a local bound once to another class",
        ),
        (
            "    assert Eligible().check(5) == True\n    assert Sub().check(3) == True\n",
            "a subclass, as for the relation layer",
        ),
        (
            "    assert Eligible().check(5) == True\n    assert (Other()).check(3) == True\n",
            "a parenthesised construction of another class",
        ),
    ] {
        assert_eq!(class_of(3, body)?, ExposureClass::WeaklyExposed, "{why}");
    }
    Ok(())
}

#[test]
fn an_owner_receiver_with_the_same_input_still_credits() -> Result<(), String> {
    for (body, why) in [
        (
            "    assert Eligible().check(5) == True\n    assert Eligible().check(3) == True\n",
            "inline construction of the owner class",
        ),
        (
            "    owner = Eligible()\n    assert owner.check(5) == True\n    assert owner.check(3) == True\n",
            "a local bound once to the owner class",
        ),
    ] {
        assert_eq!(class_of(3, body)?, ExposureClass::Exposed, "{why}");
    }
    Ok(())
}

#[test]
fn an_alias_or_qualified_owner_class_keeps_its_credit() -> Result<(), String> {
    let owner_calls = "    assert Eligible().check(5) == True\n";
    for (module, body, why) in [
        (
            "from src.elig import Eligible as E, Eligible\n",
            "    assert E().check(3) == True\n",
            "an import alias of the owner class",
        ),
        (
            "import src.elig as m\nfrom src.elig import Eligible\n",
            "    assert m.Eligible().check(3) == True\n",
            "the owner class through its module",
        ),
        (
            IMPORTS,
            "    E = Eligible\n    assert E().check(3) == True\n",
            "a body alias of the owner class",
        ),
        (
            IMPORTS,
            "    for E in (Eligible,):\n        assert E().check(3) == True\n",
            "a loop target bound to the owner class",
        ),
        (
            "from src.elig import Eligible\nE = Eligible\n",
            "    assert E().check(3) == True\n",
            "a test-module alias of the owner class",
        ),
    ] {
        assert_ne!(
            class_with_module(3, module, &format!("{owner_calls}{body}"))?,
            ExposureClass::WeaklyExposed,
            "{why}"
        );
    }
    Ok(())
}

#[test]
fn an_imported_other_class_is_no_static_method_receiver() -> Result<(), String> {
    assert_eq!(
        class_of(
            7,
            "    assert Eligible.allowed(5) == True\n    assert Other.allowed(3) == True\n",
        )?,
        ExposureClass::WeaklyExposed,
    );
    assert_eq!(
        class_of(
            7,
            "    assert Eligible.allowed(5) == True\n    assert Eligible.allowed(3) == True\n",
        )?,
        ExposureClass::Exposed,
    );
    Ok(())
}
