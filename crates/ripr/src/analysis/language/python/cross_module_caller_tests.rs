#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Tests for the `cross_module_caller_call` relation (#12955): a test in
//! another package that reaches a changed top-level helper only through a
//! function of another module that imports and calls it reads
//! `static_unknown` with the caller named, never `no_static_path` and never a
//! graded gap. Bindings this adapter cannot read exactly make no edge.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const CORE_PY: &str =
    "def discount(price):\n    if price > 100:\n        return price - 10\n    return price\n";
const WRAPPER_PY: &str =
    "from wscore.core import discount\n\n\ndef checkout(price):\n    return discount(price)\n";
const CHECKOUT_TEST_PY: &str = "from app.app import checkout\n\n\ndef test_checkout_at_boundary():\n    assert checkout(100) == 90\n";

fn finding_with(sources: &[(&str, &str)], tests_source: &str) -> Result<Finding, String> {
    let mut owners = extract_owners(Path::new("wscore/core.py"), CORE_PY);
    for (file, source) in sources {
        owners.extend(extract_owners(Path::new(file), source));
    }
    let tests = extract_tests(Path::new("app/tests/test_t.py"), tests_source);
    assert!(
        owners
            .iter()
            .any(|owner| owner.file == Path::new("wscore/core.py") && owner.name == "discount"),
        "fixture must parse the changed owner"
    );
    assert!(!tests.is_empty(), "fixture must parse the test");
    classify_change(
        Path::new("wscore/core.py"),
        2,
        "    if price >= 100:",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding for the changed helper line".to_string())
}

/// `through` is the evidence spelling of the functions between `caller` and
/// the owner (#17855): empty when `caller` calls `discount` itself.
fn assert_cross_module_unknown(finding: &Finding, caller: &str, through: &str) {
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MissingImportGraph),
        "{finding:?}"
    );
    assert_eq!(finding.related_tests.len(), 1, "{finding:?}");
    let row = &finding.related_tests[0];
    assert_eq!(row.name, "test_checkout_at_boundary");
    assert_eq!(row.oracle, None, "cross-module reach carries no oracle");
    for expected in [
        "related_test_relation: cross_module_caller_call (test_checkout_at_boundary)".to_string(),
        "related_test_uncertain: cross_module_caller_call (test_checkout_at_boundary)".to_string(),
        format!(
            "cross_module_caller_call: {caller} calls discount{through} (test_checkout_at_boundary)"
        ),
    ] {
        assert!(
            finding.evidence.contains(&expected),
            "missing `{expected}` in {:?}",
            finding.evidence
        );
    }
    assert!(
        finding.missing.iter().any(|line| line
            .contains("related tests reach `discount` only through functions of other modules")
            && line.contains(caller)),
        "the missing line must name the cross-module caller: {:?}",
        finding.missing
    );
}

#[test]
fn given_a_wrapper_in_another_package_when_its_test_pins_it_then_the_helper_reads_static_unknown()
-> Result<(), String> {
    let finding = finding_with(&[("app/app.py", WRAPPER_PY)], CHECKOUT_TEST_PY)?;
    assert_cross_module_unknown(&finding, "checkout (app/app.py)", "");
    Ok(())
}

#[test]
fn given_an_aliased_import_then_the_alias_call_is_the_edge() -> Result<(), String> {
    let wrapper = "from wscore.core import discount as cut\n\n\ndef checkout(price):\n    return cut(price)\n";
    let finding = finding_with(&[("app/app.py", wrapper)], CHECKOUT_TEST_PY)?;
    assert_cross_module_unknown(&finding, "checkout (app/app.py)", "");
    Ok(())
}

#[test]
fn given_a_module_import_then_the_module_qualified_call_is_the_edge() -> Result<(), String> {
    // #17854: the wrapper binds the helper's module, not the helper, and
    // calls it as `module.helper(...)`.
    for wrapper in [
        "from wscore import core\n\n\ndef checkout(price):\n    return core.discount(price)\n",
        "import wscore.core as pricing\n\n\ndef checkout(price):\n    return pricing.discount(price)\n",
        "from wscore import core as pricing\n\n\ndef checkout(price):\n    return pricing.discount(price)\n",
    ] {
        let finding = finding_with(&[("app/app.py", wrapper)], CHECKOUT_TEST_PY)?;
        assert_cross_module_unknown(&finding, "checkout (app/app.py)", "");
    }
    Ok(())
}

#[test]
fn attribute_callees_read_one_bare_unbound_receiver() {
    let parameters = [PythonParameter {
        name: "handle".to_string(),
        default: None,
        keyword_only: false,
        positional_only: false,
    }];
    let text = "def run(handle):\n    local = make()\n    # core.hidden(1)\n    text = \"core.quoted(1)\"\n    return core.discount(1) + pkg.core.deep(2) + handle.read() + local.go() + core.discount(3)\n";
    assert_eq!(
        super::module_callees::attribute_callees(text, &parameters),
        vec!["core.discount".to_string()]
    );
}

#[test]
fn given_a_same_module_hop_behind_the_importer_then_the_chain_is_followed() -> Result<(), String> {
    let wrapper = "from wscore.core import discount\n\n\ndef _apply(price):\n    return discount(price)\n\n\ndef checkout(price):\n    return _apply(price)\n";
    let finding = finding_with(&[("app/app.py", wrapper)], CHECKOUT_TEST_PY)?;
    assert_cross_module_unknown(&finding, "checkout (app/app.py)", " through _apply");
    Ok(())
}

#[test]
fn given_no_test_calls_the_wrapper_then_it_stays_no_static_path() -> Result<(), String> {
    let unrelated = "def test_nothing():\n    assert 1 == 1\n";
    let finding = finding_with(&[("app/app.py", WRAPPER_PY)], unrelated)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    assert!(finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn given_a_binding_that_is_not_the_owner_then_no_edge_is_made() -> Result<(), String> {
    let cases = [
        // The same name from another module.
        (
            "from other.core import discount\n\n\ndef checkout(price):\n    return discount(price)\n",
            vec![("other/core.py", "def discount(price):\n    return price\n")],
        ),
        // Only another name of the owner's module is imported; `discount` is
        // a local function of the wrapper's own file.
        (
            "from wscore.core import other\n\n\ndef discount(price):\n    return price\n\n\ndef checkout(price):\n    return discount(price)\n",
            vec![],
        ),
        // The import is shadowed by a top-level def of the same name.
        (
            "from wscore.core import discount\n\n\ndef discount(price):\n    return price\n\n\ndef checkout(price):\n    return discount(price)\n",
            vec![],
        ),
        // A module receiver that is a parameter of the caller (#17854).
        (
            "from wscore import core\n\n\ndef checkout(price, core=None):\n    return core.discount(price)\n",
            vec![],
        ),
        // A module receiver the caller's body rebinds.
        (
            "from wscore import core\n\n\ndef checkout(price):\n    core = object()\n    return core.discount(price)\n",
            vec![],
        ),
        // A module receiver a module-level statement rebinds.
        (
            "from wscore import core\n\ncore = object()\n\n\ndef checkout(price):\n    return core.discount(price)\n",
            vec![],
        ),
        // The receiver is another module that also defines the name.
        (
            "from other import core\n\n\ndef checkout(price):\n    return core.discount(price)\n",
            vec![("other/core.py", "def discount(price):\n    return price\n")],
        ),
        // A longer dotted receiver is not read.
        (
            "import wscore.core\n\n\ndef checkout(price):\n    return wscore.core.discount(price)\n",
            vec![],
        ),
        // Another attribute of the module is called, not the owner.
        (
            "from wscore import core\n\n\ndef checkout(price):\n    return core.other(price)\n",
            vec![],
        ),
        // The owner is passed as a value, not called.
        (
            "from wscore.core import discount\n\n\ndef checkout(price):\n    return price\n\n\nHANDLER = discount\n",
            vec![],
        ),
        // A parameter shadows the imported name inside the caller.
        (
            "from wscore.core import discount\n\n\ndef checkout(price, discount):\n    return discount(price)\n",
            vec![],
        ),
    ];
    for (wrapper, extra) in cases {
        let mut sources = vec![("app/app.py", wrapper)];
        sources.extend(extra);
        let finding = finding_with(&sources, CHECKOUT_TEST_PY)?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "wrapper must make no edge:\n{wrapper}\n{finding:?}"
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.contains("cross_module_caller_call")),
            "{wrapper}"
        );
    }
    Ok(())
}

#[test]
fn given_a_same_module_caller_and_a_cross_module_caller_then_the_same_module_reading_holds()
-> Result<(), String> {
    let core = "def discount(price):\n    if price > 100:\n        return price - 10\n    return price\n\n\ndef total(price):\n    return discount(price)\n";
    let mut owners = extract_owners(Path::new("wscore/core.py"), core);
    owners.extend(extract_owners(Path::new("app/app.py"), WRAPPER_PY));
    let tests_source = "from app.app import checkout\nfrom wscore.core import total\n\n\ndef test_checkout_at_boundary():\n    assert checkout(100) == 90\n\n\ndef test_total():\n    assert total(100) == 90\n";
    let tests = extract_tests(Path::new("app/tests/test_t.py"), tests_source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "discount")
        .ok_or("fixture must parse discount")?;
    let relations: Vec<(String, String, bool)> =
        related_tests::helper_owner_call_candidates(owner, &owners, &tests)
            .iter()
            .map(|helper| {
                (
                    helper.candidate.test.name.clone(),
                    helper.candidate.relation.as_str().to_string(),
                    helper.cross_module,
                )
            })
            .collect();
    assert_eq!(
        relations,
        vec![
            (
                "test_checkout_at_boundary".to_string(),
                "cross_module_caller_call".to_string(),
                true
            ),
            (
                "test_total".to_string(),
                "helper_owner_call".to_string(),
                false
            ),
        ]
    );
    let finding = classify_change(
        Path::new("wscore/core.py"),
        2,
        "    if price >= 100:",
        &owners,
        &tests,
    )
    .ok_or("expected a finding")?;
    assert_ne!(
        finding.static_limit_kind,
        Some(StaticLimitKind::MissingImportGraph),
        "a same-module caller keeps the existing helper reading: {finding:?}"
    );
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn given_more_cross_module_callers_than_the_cap_then_the_owner_reads_static_unknown()
-> Result<(), String> {
    let count = related_tests::MAX_CROSS_MODULE_CALLERS + 1;
    let files: Vec<String> = (0..count)
        .map(|index| format!("app{index}/app.py"))
        .collect();
    let sources: Vec<(&str, &str)> = files
        .iter()
        .map(|file| (file.as_str(), WRAPPER_PY))
        .collect();
    let unrelated = "def test_nothing():\n    assert 1 == 1\n";
    let finding = finding_with(&sources, unrelated)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert!(
        finding.missing.iter().any(|line| line.contains(&format!(
            "more than {} functions of other modules",
            related_tests::MAX_CROSS_MODULE_CALLERS
        ))),
        "{:?}",
        finding.missing
    );

    // At the cap the callers are followed, and with no test reaching any of
    // them the owner keeps its `no_static_path` reading.
    let at_cap: Vec<(&str, &str)> = sources
        .iter()
        .take(related_tests::MAX_CROSS_MODULE_CALLERS)
        .copied()
        .collect();
    let finding = finding_with(&at_cap, unrelated)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    Ok(())
}

#[test]
fn given_a_deeper_same_module_chain_and_a_cross_module_caller_then_the_same_module_reading_holds()
-> Result<(), String> {
    // Review of #12955: the same-module caller sits two hops from the owner,
    // the cross-module caller one hop; the same-module caller still wins.
    let core = "def discount(price):\n    if price > 100:\n        return price - 10\n    return price\n\n\ndef mid(price):\n    return discount(price)\n\n\ndef outer(price):\n    return mid(price)\n";
    let mut owners = extract_owners(Path::new("wscore/core.py"), core);
    owners.extend(extract_owners(Path::new("app/app.py"), WRAPPER_PY));
    let tests_source = "from app.app import checkout\nfrom wscore.core import outer\n\n\ndef test_both():\n    assert outer(100) == 90\n    assert checkout(100) == 90\n";
    let tests = extract_tests(Path::new("app/tests/test_t.py"), tests_source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "discount")
        .ok_or("fixture must parse discount")?;
    let relations: Vec<(String, String, String)> =
        related_tests::helper_owner_call_candidates(owner, &owners, &tests)
            .iter()
            .map(|helper| {
                (
                    helper.candidate.test.name.clone(),
                    helper.candidate.relation.as_str().to_string(),
                    helper.caller.clone(),
                )
            })
            .collect();
    assert_eq!(
        relations,
        vec![(
            "test_both".to_string(),
            "helper_owner_call".to_string(),
            "outer".to_string()
        )]
    );
    Ok(())
}

#[test]
fn given_an_ambiguous_local_binding_then_no_edge_is_made() -> Result<(), String> {
    for wrapper in [
        // Two imports bind the owner's name.
        "from wscore.core import discount\nfrom wscore.core import discount as cut\n\n\ndef checkout(price):\n    return discount(price) + cut(price)\n",
        // The alias is also bound by another import.
        "from wscore.core import discount as cut\nfrom other.core import cut\n\n\ndef checkout(price):\n    return cut(price)\n",
    ] {
        let finding = finding_with(&[("app/app.py", wrapper)], CHECKOUT_TEST_PY)?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "wrapper must make no edge:\n{wrapper}\n{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn given_a_method_caller_in_another_module_then_a_same_named_bare_call_makes_no_edge()
-> Result<(), String> {
    // Devin review of #13890: `Checkout.checkout` imports and calls the owner,
    // and the test calls an unrelated `checkout` from another module without
    // ever building a `Checkout`. A method in another module is an entry only
    // for a test that calls it on its class (#23362), so no test is linked and
    // the owner keeps its reading.
    let wrapper = "from wscore.core import discount\n\n\nclass Checkout:\n    def checkout(self, price):\n        return discount(price)\n";
    let unrelated = "from other.lib import checkout\n\n\ndef test_checkout_at_boundary():\n    assert checkout(100) == 90\n";
    let finding = finding_with(
        &[
            ("app/app.py", wrapper),
            (
                "other/lib.py",
                "def checkout(price):\n    return price - 10\n",
            ),
        ],
        unrelated,
    )?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    assert!(finding.related_tests.is_empty(), "{finding:?}");
    Ok(())
}

#[test]
fn given_a_cross_module_entry_six_calls_below_the_test_then_the_reading_stays_cross_module()
-> Result<(), String> {
    // #18927: the deeper walk follows the other module's top-level callers
    // further, and the path stays marked as crossing.
    let mut wrapper = String::from(WRAPPER_PY);
    let mut callee = "checkout".to_string();
    for hop in 1..=5 {
        wrapper.push_str(&format!(
            "\n\ndef w{hop}(price):\n    return {callee}(price)\n"
        ));
        callee = format!("w{hop}");
    }
    let tests =
        "from app.app import w5\n\n\ndef test_checkout_at_boundary():\n    assert w5(100) == 90\n";
    let finding = finding_with(&[("app/app.py", &wrapper)], tests)?;
    assert_cross_module_unknown(
        &finding,
        "w5 (app/app.py)",
        " through w4 -> w3 -> w2 -> w1 -> checkout",
    );
    Ok(())
}

#[test]
fn given_a_method_behind_a_cross_module_hop_then_no_edge_is_made() -> Result<(), String> {
    // Exact-head review of #13890: past the module boundary a method is not a
    // caller at a later hop either when the test calls its name bare or on an
    // unrelated receiver.
    let tests = [
        "from app.app import Checkout\n\n\ndef test_cart():\n    cart = object()\n    assert cart.checkout(100) == 90\n",
        "def test_cart():\n    assert checkout(100) == 90\n",
    ];
    let wrappers = [
        "from wscore.core import discount\n\n\ndef _apply(price):\n    return discount(price)\n\n\nclass Checkout:\n    def checkout(self, price):\n        return _apply(price)\n",
        "from wscore.core import discount\n\n\nclass Checkout:\n    def checkout(self, price):\n        return discount(price)\n",
    ];
    for wrapper in wrappers {
        for test in tests {
            let finding = finding_with(&[("app/app.py", wrapper)], test)?;
            assert_eq!(
                finding.class,
                ExposureClass::NoStaticPath,
                "wrapper:\n{wrapper}\ntest:\n{test}\n{finding:?}"
            );
            assert!(finding.related_tests.is_empty(), "{finding:?}");
        }
    }
    Ok(())
}

/// #19926: the cross-module caller imports the owner inside its own body.
#[test]
fn given_an_import_in_the_callers_body_then_the_call_is_the_edge() -> Result<(), String> {
    for wrapper in [
        // The import and the call in the caller's own scope.
        "def checkout(price):\n    from wscore.core import discount\n    return discount(price)\n",
        // Aliased.
        "def checkout(price):\n    from wscore.core import discount as cut\n    return cut(price)\n",
        // Relative, from a sibling module of the same package.
        "def checkout(price):\n    from .core import discount\n    return discount(price)\n",
        // The call sits in a nested function the caller returns and runs
        // (cachetools `cached` -> `decorator` -> `_wrapper`).
        "def checkout(price):\n    from wscore.core import discount\n\n    def apply(value):\n        return discount(value)\n\n    return apply(price)\n",
        // The import sits in a branch of the caller's own scope.
        "def checkout(price):\n    if price:\n        from wscore.core import discount\n    return discount(price)\n",
        // The call sits in a lambda default, which runs in the caller's scope.
        "def checkout(price):\n    from wscore.core import discount\n    return (lambda value=discount(price): value)()\n",
        // A module-level binding of the same name is shadowed by the local.
        "discount = None\n\n\ndef checkout(price):\n    from wscore.core import discount\n    return discount(price)\n",
    ] {
        let file = if wrapper.contains("from .core") {
            "wscore/app.py"
        } else {
            "app/app.py"
        };
        let tests = if file == "wscore/app.py" {
            "from wscore.app import checkout\n\n\ndef test_checkout_at_boundary():\n    assert checkout(100) == 90\n"
        } else {
            CHECKOUT_TEST_PY
        };
        let finding = finding_with(&[(file, wrapper)], tests)?;
        assert_cross_module_unknown(&finding, &format!("checkout ({file})"), "");
    }
    Ok(())
}

#[test]
fn given_an_import_in_the_callers_body_behind_a_same_module_hop_then_the_chain_is_followed()
-> Result<(), String> {
    let wrapper = "def _apply(price):\n    from wscore.core import discount\n    return discount(price)\n\n\ndef checkout(price):\n    return _apply(price)\n";
    let finding = finding_with(&[("app/app.py", wrapper)], CHECKOUT_TEST_PY)?;
    assert_cross_module_unknown(&finding, "checkout (app/app.py)", " through _apply");
    Ok(())
}

#[test]
fn given_an_in_body_import_that_may_not_be_the_owner_then_no_edge_is_made() -> Result<(), String> {
    let cases = [
        // The same name from another module.
        (
            "def checkout(price):\n    from other.core import discount\n    return discount(price)\n",
            vec![("other/core.py", "def discount(price):\n    return price\n")],
        ),
        // A later local assignment shadows the import.
        (
            "def checkout(price):\n    from wscore.core import discount\n    discount = len\n    return discount(price)\n",
            vec![],
        ),
        // A second import may bind the name instead.
        (
            "def checkout(price):\n    try:\n        from wscore.core import discount\n    except ImportError:\n        from other.core import discount\n    return discount(price)\n",
            vec![("other/core.py", "def discount(price):\n    return price\n")],
        ),
        // A star parameter of the caller has the same name and the import
        // may not run.
        (
            "def checkout(price, *discount):\n    if price:\n        from wscore.core import discount\n    return discount(price)\n",
            vec![],
        ),
        // A nested class's type parameter shadows the import where it calls.
        (
            "def checkout(price):\n    from wscore.core import discount\n\n    class Box[discount]:\n        value = discount(price)\n\n    return Box.value\n",
            vec![],
        ),
        // A generator target in a nested def shadows the import.
        (
            "def checkout(price):\n    from wscore.core import discount\n\n    def total():\n        return sum(discount(price) for discount in (len,))\n\n    return total()\n",
            vec![],
        ),
        // A `global` in a nested def hands the name to the module there.
        (
            "def checkout(price):\n    from wscore.core import discount\n\n    def apply():\n        global discount\n        return discount(price)\n\n    return apply()\n",
            vec![],
        ),
        // A keyword-only parameter of the caller has the same name.
        (
            "def checkout(price, *, discount=None):\n    if price:\n        from wscore.core import discount\n    return discount(price)\n",
            vec![],
        ),
        // A `**kwargs` parameter of a nested def shadows the import.
        (
            "def checkout(price):\n    from wscore.core import discount\n\n    def apply(**discount):\n        return discount(price)\n\n    return apply()\n",
            vec![],
        ),
        // A nested def's type parameter shadows the import.
        (
            "def checkout(price):\n    from wscore.core import discount\n\n    def apply[discount](value):\n        return discount(value)\n\n    return apply(price)\n",
            vec![],
        ),
        // An `async def` nested two levels down binds the name.
        (
            "def checkout(price):\n    from wscore.core import discount\n\n    def outer():\n        async def inner():\n            discount = len\n            return discount(price)\n\n        return inner\n\n    return outer()\n",
            vec![],
        ),
        // A set comprehension target shadows the import.
        (
            "def checkout(price):\n    from wscore.core import discount\n    return {discount(price) for discount in (len,)}\n",
            vec![],
        ),
        // A dict comprehension target shadows the import.
        (
            "def checkout(price):\n    from wscore.core import discount\n    return {1: discount(price) for discount in (len,)}\n",
            vec![],
        ),
        // A walrus in the caller's scope rebinds the name.
        (
            "def checkout(price):\n    from wscore.core import discount\n    if (discount := len):\n        pass\n    return discount(price)\n",
            vec![],
        ),
        // A `with ... as` target rebinds the name.
        (
            "def checkout(price):\n    from wscore.core import discount\n    with open(price) as discount:\n        pass\n    return discount(price)\n",
            vec![],
        ),
        // A `match` capture rebinds the name.
        (
            "def checkout(price):\n    from wscore.core import discount\n    match price:\n        case [discount]:\n            pass\n    return discount(price)\n",
            vec![],
        ),
        // A nested class body binds the name.
        (
            "def checkout(price):\n    from wscore.core import discount\n\n    class Box:\n        discount = len\n        value = discount(price)\n\n    return Box.value\n",
            vec![],
        ),
        // A walrus in a lambda default rebinds the name in the caller's scope.
        (
            "def checkout(price):\n    from wscore.core import discount\n    probe = lambda value=(discount := len): value\n    return discount(price)\n",
            vec![],
        ),
        // A lambda parameter inside a lambda default shadows the import there.
        (
            "def checkout(price):\n    from wscore.core import discount\n    return (lambda value=(lambda discount: discount(price))(len): value)()\n",
            vec![],
        ),
        // A walrus in a nested def's parameter annotation rebinds the name.
        (
            "def checkout(price):\n    from wscore.core import discount\n\n    def apply(value: (discount := len)):\n        return value\n\n    return discount(price)\n",
            vec![],
        ),
        // A type alias's type parameter shadows the import in its value.
        (
            "def checkout(price):\n    from wscore.core import discount\n    type Rate[discount] = discount(price)\n    return Rate\n",
            vec![],
        ),
        // A parameter of the caller has the same name.
        (
            "def checkout(price, discount=None):\n    from wscore.core import discount\n    return discount(price)\n",
            vec![],
        ),
        // The nested function's parameter shadows the import where it calls.
        (
            "def checkout(price):\n    from wscore.core import discount\n\n    def apply(value, discount):\n        return discount(value)\n\n    return apply(price, len)\n",
            vec![],
        ),
        // A lambda parameter shadows the import where it calls.
        (
            "def checkout(price):\n    from wscore.core import discount\n    return (lambda discount: discount(price))(len)\n",
            vec![],
        ),
        // A comprehension target shadows the import where it calls.
        (
            "def checkout(price):\n    from wscore.core import discount\n    return [discount(price) for discount in (len,)][0]\n",
            vec![],
        ),
        // A nested function rebinds the name through `nonlocal`.
        (
            "def checkout(price):\n    from wscore.core import discount\n\n    def swap():\n        nonlocal discount\n        discount = len\n\n    swap()\n    return discount(price)\n",
            vec![],
        ),
        // A `global` declaration makes the import bind the module's name.
        (
            "def checkout(price):\n    global discount\n    from wscore.core import discount\n    return discount(price)\n",
            vec![],
        ),
        // The import sits only in a nested function; the caller's own call
        // reads the module's binding.
        (
            "def checkout(price):\n    def load():\n        from wscore.core import discount\n        return discount\n\n    return discount(price)\n",
            vec![],
        ),
        // The owner is imported but never called.
        (
            "def checkout(price):\n    from wscore.core import discount\n    return price\n",
            vec![],
        ),
        // The call is in a parameter default, which runs at module scope.
        (
            "def checkout(price, rate=discount(1)):\n    from wscore.core import discount\n    return price\n",
            vec![],
        ),
        // A bare call is not shown to reach a method of that name.
        (
            "class Checkout:\n    def checkout(self, price):\n        from wscore.core import discount\n        return discount(price)\n",
            vec![],
        ),
    ];
    for (wrapper, extra) in cases {
        let mut sources = vec![("app/app.py", wrapper)];
        sources.extend(extra);
        let finding = finding_with(&sources, CHECKOUT_TEST_PY)?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "wrapper must make no edge:\n{wrapper}\n{finding:?}"
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.contains("cross_module_caller_call")),
            "{wrapper}"
        );
    }
    Ok(())
}

#[test]
fn own_scope_import_callees_record_only_exact_called_imports() -> Result<(), String> {
    let source = "def run(value):\n    from pkg.core import alpha, beta as b, gamma\n    from pkg.other import delta\n    delta = 1\n    return alpha(value) + b(value) + gamma\n";
    let owners = extract_owners(Path::new("app/run.py"), source);
    let run = owners
        .iter()
        .find(|owner| owner.name == "run")
        .ok_or("fixture must parse run")?;
    let recorded: Vec<(&str, &str, &str)> = run
        .local_import_callees
        .iter()
        .map(|import| {
            (
                import.alias.as_str(),
                import.imported.as_str(),
                import.source_module.as_str(),
            )
        })
        .collect();
    assert_eq!(
        recorded,
        vec![("alpha", "alpha", "pkg.core"), ("b", "beta", "pkg.core")]
    );
    Ok(())
}
