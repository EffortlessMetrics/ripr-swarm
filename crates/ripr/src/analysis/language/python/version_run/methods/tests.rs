#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Edits of a method whose test builds the object (#21365).

use super::super::equal_answers::tests::finding;
use crate::domain::ExposureClass;

const CART: &str = "class Cart:\n    rate = 2\n\n    def __init__(self, limit, on=True):\n        self.limit = limit\n        self.on = on\n\n    def big(self, x):\n        return EDIT\n";

/// The class of the edit under `tests`, which import `Cart`.
fn class_of(source: &str, old: &str, new: &str, tests: &str) -> Result<ExposureClass, String> {
    let tests = format!("from src.m import Cart\n\n\n{tests}");
    Ok(finding(source, old, new, &tests)?.class)
}

/// Each edit with an argument at the bound, which tells the versions apart.
const EDITS: [(&str, &str, i32); 4] = [
    ("x > self.limit", "x >= self.limit", 1000),
    ("x + 1 > self.limit", "x + 1 >= self.limit", 999),
    ("x > self.rate * 500", "x >= self.rate * 500", 1000),
    ("x > 1000 and self.on", "x >= 1000 and self.on", 1000),
];

#[test]
fn a_method_every_call_answers_alike_earns_no_credit() -> Result<(), String> {
    for (old, new, _) in EDITS {
        for tests in [
            "def test_big():\n    assert Cart(1000).big(3) is False\n",
            "def test_big():\n    cart = Cart(1000)\n    assert cart.big(3) is False\n    assert cart.big(5000) is True\n",
            "def test_big():\n    assert Cart(limit=1000, on=False).big(x=3) is False\n",
        ] {
            assert_eq!(
                class_of(CART, old, new, tests)?,
                ExposureClass::WeaklyExposed,
                "{old} -> {new}:\n{tests}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_object_that_tells_the_versions_apart_keeps_the_credit() -> Result<(), String> {
    let far = "\n\ndef test_far():\n    assert Cart(1000).big(3) is False\n";
    for (old, new, at) in EDITS {
        for test in [
            format!("def test_big():\n    assert Cart(1000).big({at}) is False\n"),
            format!(
                "def test_big():\n    cart = Cart(limit=1000)\n    assert cart.big({at}) is False\n"
            ),
            format!(
                "def test_big():\n    cart = Cart(5)\n    cart.limit = 1000\n    assert cart.big({at}) is False\n"
            ),
            format!(
                "def test_big():\n    cart = Cart(5)\n    other = cart\n    other.limit = 1000\n    assert cart.big({at}) is False\n"
            ),
            format!(
                "def build(n):\n    return Cart(n)\n\n\ndef test_big():\n    assert build(1000).big({at}) is False\n"
            ),
            format!("def test_big():\n    f = Cart(1000).big\n    assert f({at}) is False\n"),
            format!(
                "class Small(Cart):\n    pass\n\n\ndef test_big():\n    assert Small(1000).big({at}) is False\n"
            ),
        ] {
            let tests = format!("{test}{far}");
            assert_eq!(
                class_of(CART, old, new, &tests)?,
                ExposureClass::Exposed,
                "{old} -> {new}:\n{tests}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_class_whose_objects_are_not_what_init_makes_them_keeps_the_credit() -> Result<(), String> {
    let test = "def test_big():\n    assert Cart(1000).big(3) is False\n";
    for (from, to) in [
        // A base may hold a hook or another `big`.
        ("class Cart:", "class Cart(Base):"),
        ("class Cart:", "@register\nclass Cart:"),
        // The attribute is read through a property.
        (
            "    rate = 2\n",
            "    @property\n    def limit(self):\n        return 3\n",
        ),
        (
            "    rate = 2\n",
            "    def __getattribute__(self, name):\n        return 3\n",
        ),
        // `__init__` hands the object on.
        (
            "        self.on = on\n",
            "        self.on = on\n        tune(self)\n",
        ),
        // The method changes its object, or calls through it.
        (
            "    def big(self, x):\n",
            "    def big(self, x):\n        self.limit = 3\n",
        ),
        (
            "    def big(self, x):\n",
            "    def big(self, x):\n        self.tune()\n",
        ),
    ] {
        let source = CART.replacen(from, to, 1);
        assert_ne!(source, CART);
        assert_eq!(
            class_of(&source, "x > self.limit", "x >= self.limit", test)?,
            ExposureClass::Exposed,
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn the_message_spells_the_object_with_the_call() -> Result<(), String> {
    let test = "def test_big():\n    assert Cart(1000).big(3) is False\n";
    let finding = finding(
        CART,
        "x > self.limit",
        "x >= self.limit",
        &format!("from src.m import Cart\n\n\n{test}"),
    )?;
    let text = format!("{:?}", finding.activation.missing_discriminators);
    assert!(text.contains("Cart(1000).big(3)"), "{text}");
    assert!(text.contains("x == 1000"), "{text}");
    Ok(())
}
