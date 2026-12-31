#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Named module-constant resolution for Python predicate boundaries (#4227):
//! which names resolve, which stay unresolved because something can rebind
//! them, and what the boundary classification does with each.

use super::super::classify::classify_change;
use super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const OWNER: &str = "def discounted_total(amount):\n    if amount >= DISCOUNT_THRESHOLD:\n        return amount - amount // 10\n    return amount\n";
const OFF_BOUNDARY_TESTS: &str = "from src.pricing import discounted_total\n\ndef test_below():\n    assert discounted_total(5_000) == 5_000\n\ndef test_above():\n    assert discounted_total(20_000) == 18_000\n";

/// Constants visible in `discounted_total` after `prelude` at module scope.
fn visible_constants(prelude: &str) -> Vec<(String, String)> {
    let source = format!("{prelude}\n{OWNER}");
    extract_owners(Path::new("src/pricing.py"), &source)
        .into_iter()
        .find(|owner| owner.name == "discounted_total")
        .map(|owner| {
            owner
                .module_constants
                .into_iter()
                .map(|constant| (constant.name, constant.value))
                .collect()
        })
        .unwrap_or_default()
}

fn threshold() -> Vec<(String, String)> {
    vec![("DISCOUNT_THRESHOLD".to_string(), "10000".to_string())]
}

/// Classify the changed predicate for `prelude` + the pricing owner.
fn classify(prelude: &str, tests: &str) -> Result<Finding, String> {
    let source = format!("{prelude}\n{OWNER}");
    let line = source
        .lines()
        .position(|line| line.contains("if amount >= DISCOUNT_THRESHOLD"))
        .map(|index| index + 1)
        .ok_or("fixture must contain the changed predicate")?;
    let file = Path::new("src/pricing.py");
    let owners = extract_owners(file, &source);
    let tests = extract_tests(Path::new("tests/test_pricing.py"), tests);
    classify_change(
        file,
        line,
        "    if amount >= DISCOUNT_THRESHOLD:",
        &owners,
        &tests,
    )
    .ok_or_else(|| "changed predicate must classify".to_string())
}

fn discriminators(finding: &Finding) -> Vec<&str> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.as_str())
        .collect()
}

#[test]
fn literal_bound_once_resolves_to_its_canonical_value() {
    assert_eq!(
        visible_constants("DISCOUNT_THRESHOLD = 10_000\n"),
        threshold()
    );
    assert_eq!(
        visible_constants("DISCOUNT_THRESHOLD: int = 10_000\n"),
        threshold()
    );
}

#[test]
fn rebindable_or_non_literal_names_stay_unresolved() {
    let cases = [
        (
            "reassigned",
            "DISCOUNT_THRESHOLD = 10_000\nDISCOUNT_THRESHOLD = 5_000\n",
        ),
        (
            "augmented",
            "DISCOUNT_THRESHOLD = 10_000\nDISCOUNT_THRESHOLD += 1\n",
        ),
        ("non-literal", "DISCOUNT_THRESHOLD = int('10000')\n"),
        (
            "conditional",
            "DISCOUNT_THRESHOLD = 10_000\nif DEBUG:\n    DISCOUNT_THRESHOLD = 1\n",
        ),
        (
            "tuple target",
            "DISCOUNT_THRESHOLD = 10_000\nDISCOUNT_THRESHOLD, OTHER = 1, 2\n",
        ),
        (
            "for target",
            "DISCOUNT_THRESHOLD = 10_000\nfor DISCOUNT_THRESHOLD in range(3):\n    pass\n",
        ),
        (
            "import",
            "DISCOUNT_THRESHOLD = 10_000\nfrom config import DISCOUNT_THRESHOLD\n",
        ),
        (
            "global",
            "DISCOUNT_THRESHOLD = 10_000\ndef configure(value):\n    global DISCOUNT_THRESHOLD\n    DISCOUNT_THRESHOLD = value\n",
        ),
        (
            "walrus",
            "DISCOUNT_THRESHOLD = 10_000\nprint(DISCOUNT_THRESHOLD := 5)\n",
        ),
        (
            "star import",
            "DISCOUNT_THRESHOLD = 10_000\nfrom config import *\n",
        ),
        (
            "globals()",
            "DISCOUNT_THRESHOLD = 10_000\nglobals ()['DISCOUNT_THRESHOLD'] = 1\n",
        ),
        (
            "exec",
            "DISCOUNT_THRESHOLD = 10_000\nexec('DISCOUNT_THRESHOLD = 5')\n",
        ),
        (
            "sys.modules",
            "import sys\nDISCOUNT_THRESHOLD = 10_000\nsys.modules[__name__].DISCOUNT_THRESHOLD = 5\n",
        ),
        (
            "vars()",
            "DISCOUNT_THRESHOLD = 10_000\nvars()['DISCOUNT_THRESHOLD'] = 5\n",
        ),
        (
            "mock.patch",
            "from unittest import mock\nDISCOUNT_THRESHOLD = 10_000\nmock.patch(f'{__name__}.DISCOUNT_THRESHOLD', 5).start()\n",
        ),
        (
            "patch.object",
            "import sys\nfrom unittest.mock import patch\nDISCOUNT_THRESHOLD = 10_000\npatch.object(sys.modules[__name__], 'DISCOUNT_THRESHOLD', 5)\n",
        ),
        (
            "self-alias attribute in a helper",
            "import pricing as _self\nDISCOUNT_THRESHOLD = 10_000\ndef tweak():\n    _self.DISCOUNT_THRESHOLD = 5\n",
        ),
        (
            "self-alias augmented attribute",
            "import pricing as _self\nDISCOUNT_THRESHOLD = 10_000\n_self.DISCOUNT_THRESHOLD += 1\n",
        ),
        (
            "match",
            "DISCOUNT_THRESHOLD = 10_000\nmatch MODE:\n    case DISCOUNT_THRESHOLD:\n        pass\n",
        ),
    ];
    for (label, prelude) in cases {
        assert_eq!(visible_constants(prelude), Vec::new(), "{label}");
    }
}

/// Control for the self-alias cases: an attribute write that names a
/// different attribute leaves the constant resolved.
#[test]
fn unrelated_attribute_assignment_keeps_the_constant() {
    assert_eq!(
        visible_constants("import config\nDISCOUNT_THRESHOLD = 10_000\nconfig.OTHER_LIMIT = 5\n"),
        threshold()
    );
}

#[test]
fn owner_local_bindings_shadow_the_module_constant() {
    let source = "DISCOUNT_THRESHOLD = 10_000\n\ndef local(amount):\n    DISCOUNT_THRESHOLD = 5\n    return amount >= DISCOUNT_THRESHOLD\n\ndef param(amount, DISCOUNT_THRESHOLD):\n    return amount >= DISCOUNT_THRESHOLD\n\ndef plain(amount):\n    return amount >= DISCOUNT_THRESHOLD\n";
    let owners = extract_owners(Path::new("src/pricing.py"), source);
    let constants = |name: &str| {
        owners
            .iter()
            .find(|owner| owner.name == name)
            .map(|owner| owner.module_constants.len())
    };
    assert_eq!(constants("local"), Some(0));
    assert_eq!(constants("param"), Some(0));
    assert_eq!(constants("plain"), Some(1));
}

#[test]
fn owner_with_a_nested_scope_sees_no_constants() {
    // A changed line inside `check` is attributed to `discounted_total`, and
    // `check`'s parameter shadows the module constant there.
    let source = "DISCOUNT_THRESHOLD = 10_000\n\ndef nested(amount, tier):\n    def check(DISCOUNT_THRESHOLD):\n        return amount >= DISCOUNT_THRESHOLD\n    return check(tier)\n\ndef lam(amount):\n    check = lambda DISCOUNT_THRESHOLD: amount >= DISCOUNT_THRESHOLD\n    return check(5)\n";
    let owners = extract_owners(Path::new("src/pricing.py"), source);
    for name in ["nested", "lam"] {
        let constants = owners
            .iter()
            .find(|owner| owner.name == name)
            .map(|owner| owner.module_constants.len());
        assert_eq!(constants, Some(0), "{name}");
    }
}

#[test]
fn off_boundary_calls_name_the_constant_boundary_with_its_value() -> Result<(), String> {
    let finding = classify("DISCOUNT_THRESHOLD = 10_000\n", OFF_BOUNDARY_TESTS)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(discriminators(&finding), ["amount == DISCOUNT_THRESHOLD"]);
    let reason = &finding.activation.missing_discriminators[0].reason;
    assert!(
        reason.contains("DISCOUNT_THRESHOLD = 10000 at line 1")
            && reason.contains("observed amount values: 20000, 5000"),
        "{reason}"
    );
    Ok(())
}

#[test]
fn rebound_constant_names_no_repair_target() -> Result<(), String> {
    let finding = classify(
        "DISCOUNT_THRESHOLD = 10_000\n\ndef configure(value):\n    global DISCOUNT_THRESHOLD\n    DISCOUNT_THRESHOLD = value\n",
        OFF_BOUNDARY_TESTS,
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(discriminators(&finding).is_empty());
    assert!(
        finding
            .confidence_basis
            .contains(&crate::domain::ConfidenceCap::BoundaryInputNotEstablished)
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|reason| reason.contains("cannot bind `DISCOUNT_THRESHOLD` to a test input"))
    );
    Ok(())
}

#[test]
fn boundary_call_by_literal_or_imported_constant_is_exposed() -> Result<(), String> {
    // Each variant keeps the off-boundary literal calls, so the rule is engaged
    // and only a call that binds `amount` to 10000 can credit `exposed`.
    let at_boundary = [
        ("", "discounted_total(10_000)"),
        (
            "from src.pricing import DISCOUNT_THRESHOLD\n",
            "discounted_total(DISCOUNT_THRESHOLD)",
        ),
        (
            "from src.pricing import DISCOUNT_THRESHOLD as T\n",
            "discounted_total(T)",
        ),
        (
            "import src.pricing as pricing\n",
            "discounted_total(pricing.DISCOUNT_THRESHOLD)",
        ),
    ];
    for (import, call) in at_boundary {
        let tests =
            format!("{import}{OFF_BOUNDARY_TESTS}\ndef test_at():\n    assert {call} == 9_000\n");
        let finding = classify("DISCOUNT_THRESHOLD = 10_000\n", &tests)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{tests}");
    }
    Ok(())
}

#[test]
fn constant_name_not_imported_from_the_owner_module_does_not_bind() -> Result<(), String> {
    // Same name, different module: the argument is not the owner's constant.
    let tests = "from src.pricing import discounted_total\nfrom config import DISCOUNT_THRESHOLD\n\ndef test_other():\n    assert discounted_total(5_000) == 5_000\n    assert discounted_total(DISCOUNT_THRESHOLD) == 9_000\n";
    let finding = classify("DISCOUNT_THRESHOLD = 10_000\n", tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    // The wrong-module call does not bind the owner's constant, and its
    // unresolved input could sit on the boundary, so no concrete
    // discriminator is named (#10990).
    assert!(
        discriminators(&finding).is_empty(),
        "{:?}",
        discriminators(&finding)
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("unresolved inputs")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn test_side_rebinding_blocks_the_imported_constant_binding() -> Result<(), String> {
    // Each test passes a name that no longer holds the owner's 10000, next to
    // an off-boundary literal call that engages the rule.
    let rebound = [
        (
            "module reassignment",
            "from src.pricing import DISCOUNT_THRESHOLD, discounted_total\nDISCOUNT_THRESHOLD = 5\n",
            "",
        ),
        (
            "test local",
            "from src.pricing import DISCOUNT_THRESHOLD, discounted_total\n",
            "    DISCOUNT_THRESHOLD = 5\n",
        ),
        (
            "function-level import",
            "from src.pricing import DISCOUNT_THRESHOLD, discounted_total\n",
            "    from src.other import DISCOUNT_THRESHOLD\n",
        ),
        (
            "autouse fixture declaring global",
            "import pytest\nfrom src.pricing import DISCOUNT_THRESHOLD, discounted_total\n\n@pytest.fixture(autouse=True)\ndef shift():\n    global DISCOUNT_THRESHOLD\n    DISCOUNT_THRESHOLD = 5\n",
            "",
        ),
        (
            "later module import",
            "from src.pricing import DISCOUNT_THRESHOLD, discounted_total\nfrom src.other import DISCOUNT_THRESHOLD\n",
            "",
        ),
    ];
    for (label, header, prefix) in rebound {
        let tests = format!(
            "{header}\ndef test_mixed():\n{prefix}    assert discounted_total(20_000) == 18_000\n    assert discounted_total(DISCOUNT_THRESHOLD) == 9_000\n"
        );
        let finding = classify("DISCOUNT_THRESHOLD = 10_000\n", &tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    let parametrized = "import pytest\nfrom src.pricing import DISCOUNT_THRESHOLD, discounted_total\n\n@pytest.mark.parametrize('DISCOUNT_THRESHOLD', [5])\ndef test_param(DISCOUNT_THRESHOLD):\n    assert discounted_total(20_000) == 18_000\n    assert discounted_total(DISCOUNT_THRESHOLD) == 9_000\n";
    let finding = classify("DISCOUNT_THRESHOLD = 10_000\n", parametrized)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "parametrized");
    Ok(())
}

#[test]
fn test_file_attribute_assignment_unresolves_the_constant() -> Result<(), String> {
    // `pricing.DISCOUNT_THRESHOLD = 5` rewrites the owner's constant at
    // runtime, so the boundary is not named as a repair target.
    let tests = format!(
        "import src.pricing as pricing\n{OFF_BOUNDARY_TESTS}\ndef test_patched():\n    pricing.DISCOUNT_THRESHOLD = 5\n    assert discounted_total(5) == 4\n"
    );
    let finding = classify("DISCOUNT_THRESHOLD = 10_000\n", &tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(discriminators(&finding).is_empty());
    Ok(())
}

/// #4429 review: a related test file that patches the constant through
/// `unittest.mock` rewrites it without an attribute assignment, so the file
/// counts as a dynamic writer of every attribute.
#[test]
fn mock_patching_in_a_test_file_counts_as_a_dynamic_writer() {
    for source in [
        "from unittest import mock\n\n@mock.patch('pricing.DISCOUNT_THRESHOLD', 5)\ndef test_x():\n    pass\n",
        "from unittest.mock import patch\nimport pricing\n\ndef test_x():\n    with patch.object(pricing, 'DISCOUNT_THRESHOLD', 5):\n        pass\n",
        "import pricing\n\neval(\"globals()\")[\"DISCOUNT_THRESHOLD\"] = 5000\n",
    ] {
        assert!(super::writes_namespace_dynamically(source), "{source}");
    }
    assert!(!super::writes_namespace_dynamically(
        "import pricing\n\ndef test_x():\n    assert pricing.shipping(5_000) == 0\n"
    ));
}

/// #11102: an import names a writer without calling it.
#[test]
fn importing_a_writer_name_is_not_a_dynamic_write() {
    for source in [
        "from unittest.mock import patch\n\ndef test_x():\n    assert 1\n",
        "from unittest.mock import (\n    call,\n    patch,\n)\n",
        "import os; from unittest.mock import patch\n",
        "# note\n\nfrom unittest.mock import patch\n",
    ] {
        assert!(!super::writes_namespace_dynamically(source), "{source}");
    }
    for source in [
        "from unittest.mock import patch as p\n",
        "from unittest.mock import patch\n\npatch('pkg.X', 5)\n",
        "from unittest.mock import patch\n\n@patch('pkg.X', 5)\ndef test_x(m):\n    pass\n",
        "import os; setattr(os, 'x', 1)\n",
        "from importlib import reload as r\n",
        "from unittest.mock import (\n    patch  # c\n    as p,\n)\n",
    ] {
        assert!(super::writes_namespace_dynamically(source), "{source}");
    }
}

/// #18112: a module-bound `patch` (parameter, def, attribute, dict key) is
/// not `unittest.mock.patch`; only a `patch` that can be mock's still writes.
#[test]
fn module_bound_patch_is_not_a_dynamic_write_but_mock_patch_is() {
    for source in [
        "class Version:\n    def __init__(self, major, minor, patch=0):\n        self._patch = patch\n\n    @property\n    def patch(self):\n        return self._patch\n\n    def to_dict(self):\n        return {\"patch\": self.patch}\n",
        "def bump(version, patch):\n    return version.patch + patch\n",
        // An f-string reading the attribute names no writer.
        "class Ver:\n    def __str__(self):\n        return f\"{self.patch}-{self.pre}\"\n",
        // Accepted gap (#18112): a mock module passed in as a parameter is not
        // followed, so a target the call does not spell is not seen (#18337).
        "def f(mock_lib, target):\n    mock_lib.patch(target, 5)\n",
    ] {
        assert!(!super::writes_namespace_dynamically(source), "{source}");
    }
    for source in [
        "from unittest.mock import patch\n\n@patch('pkg.X', 5)\ndef f(m):\n    pass\n",
        "import mock\n\ndef f():\n    mock.patch('pkg.X', 5)\n",
        "from unittest import mock\n\ndef f():\n    mock.patch.object(pkg, 'X', 5)\n",
        "import unittest.mock\n\ndef f():\n    unittest.mock.patch('pkg.X', 5)\n",
        "from unittest import mock as m\n\ndef f():\n    m.patch('pkg.X', 5)\n",
        "from unittest.mock import *\n\ndef f():\n    patch('pkg.X', 5)\n",
        "def test_x(mocker):\n    mocker.patch('pkg.X', 5)\n",
        "def test_x(class_mocker):\n    class_mocker.patch('pkg.X', 5)\n",
        "def test_x(session_mocker):\n    session_mocker.patch('pkg.X', 5)\n",
        "def test_x(module_mocker):\n    module_mocker.patch('pkg.X', 5)\n",
        "def test_x(package_mocker):\n    package_mocker.patch('pkg.X', 5)\n",
        "import importlib\n\ndef f():\n    importlib.import_module('unittest.mock').patch('pkg.X', 5)\n",
        "from helpers import patch as p\n",
        // #18337: an import after a suite colon binds `patch` too; `helpers`
        // may re-export `unittest.mock.patch`, and no `mock` token is present.
        "if True: from helpers import patch\n\npatch('pkg.X', 5)\n",
        "try: from helpers import patch\nexcept ImportError: pass\n\npatch('pkg.X', 5)\n",
        "if True: import helpers; from helpers import patch\n\npatch('pkg.X', 5)\n",
        "class C: from helpers import patch\n\nC.patch('pkg.X', 5)\n",
        // A source module that patches its own class at import.
        "from unittest.mock import patch\n\nclass Ver:\n    def f(self):\n        return 1\n\npatch.object(Ver, \"f\", lambda self: 2).start()\n",
        "from unittest import mock\n\nclass Ver:\n    def f(self):\n        return 1\n\nmock.patch.object(Ver, \"f\", lambda self: 2).start()\n",
        "from unittest.mock import patch\n\ndef s(v):\n    return f\"{patch.object(v, 'f', 1)}\"\n",
    ] {
        assert!(super::writes_namespace_dynamically(source), "{source}");
    }
}

/// #18337: `import helpers` binds no name `patch`, but `helpers.patch` is
/// mock's when `helpers` re-exports it, and no `mock` token is present.
#[test]
fn patch_read_off_an_imported_name_is_a_dynamic_write() {
    const CALL: &str = "(\"demo.LIMIT\", 5).start()\n";
    for before_call in [
        "import helpers\n\ndef arm():\n    helpers.patch",
        "import helpers as h\n\ndef arm():\n    h.patch",
        "import helpers\n\ndef arm():\n    getattr(helpers, \"patch\")",
        // The other ways to reach the same attribute.
        "import helpers\n\ndef arm():\n    helpers.tools.patch",
        "import helpers.tools\n\ndef arm():\n    helpers.tools.patch",
        "from pkg import helpers, other as h\n\ndef arm():\n    h.patch",
        "if True: import helpers\n\nhelpers.patch",
        "import helpers\nh = helpers\n\ndef arm():\n    h.patch",
        "import helpers\nh: object = helpers\n\ndef arm():\n    h.patch",
        "import helpers\nstart = helpers.patch\nstart",
        "import helpers\n(helpers).patch",
        "import helpers\n(h := helpers).patch",
        "import helpers\n\ndef arm(h=helpers):\n    h.patch",
        "import helpers\n\ndef get():\n    return helpers\n\nget().patch",
        "import helpers\n\nclass Box:\n    lib = helpers\n\nBox.lib.patch",
        "import helpers\n\nclass Box:\n    def __init__(self):\n        self.lib = helpers\n\n    def arm(self):\n        self.lib.patch",
        "import helpers\nfor h in (helpers,):\n    h.patch",
        "import helpers\nwith helpers.tools() as tool:\n    tool.patch",
        "import helpers\nh = helpers\ngetattr(h, \"patch\")",
        "import helpers\nNAME = \"patch\"\ngetattr(helpers, NAME)",
        "import helpers\nfrom operator import attrgetter\nattrgetter(\"patch\")(helpers)",
        "from pydoc import locate\nlocate(\"helpers.patch\")",
    ] {
        let source = format!("{before_call}{CALL}");
        assert!(super::writes_namespace_dynamically(&source), "{source}");
    }
    for source in [
        "import helpers\n\n@helpers.patch(\"demo.LIMIT\", 5)\ndef arm():\n    pass\n",
        "import helpers\nhelpers.patch.object(demo, \"LIMIT\", 5).start()\n",
        "import helpers\nf\"{helpers.patch('demo.LIMIT', 5).start()}\"\n",
        "import helpers\n\ndef get():\n    return helpers.patch\n",
    ] {
        assert!(super::writes_namespace_dynamically(source), "{source}");
    }
}

/// #18337: a module can reach the call as a value, with nothing here naming
/// where it came from. The call's own shape says it is mock's.
#[test]
fn patch_called_the_way_mock_is_called_is_a_dynamic_write_off_any_receiver() {
    for source in [
        "import helpers\n\ndef go(m):\n    m.patch(\"demo.LIMIT\", 5).start()\n\ndef arm():\n    go(helpers)\n",
        // The test passes `helpers` in, or sets the attribute.
        "def arm(m):\n    m.patch(\"demo.LIMIT\", 5).start()\n",
        "class Tools:\n    tool = None\n\ndef arm():\n    Tools.tool.patch(\"demo.LIMIT\", 5).start()\n",
        "import helpers\n\ndef arm():\n    (lambda m: m.patch(\"demo.LIMIT\", 5).start())(helpers)\n",
        "import helpers\n\ndef arm():\n    list(map(lambda m: m.patch(\"demo.LIMIT\", 5).start(), [helpers]))\n",
        "def go(*m):\n    m[0].patch(\"demo.LIMIT\", 5).start()\n",
        "import helpers\n\ndef arm():\n    match helpers:\n        case tool:\n            tool.patch(\"demo.LIMIT\", 5).start()\n",
        // Other spellings of the target, and the other patchers.
        "def arm(m):\n    m.patch(\n        \"demo.\"\n        \"LIMIT\",\n        5,\n    ).start()\n",
        "def arm(m):\n    m.patch(target=\"demo.LIMIT\", new=5).start()\n",
        "def arm(m, demo):\n    m.patch.object(demo, \"LIMIT\", 5).start()\n",
        "def arm(m, demo):\n    m.patch.dict(demo.__dict__, LIMIT=5).start()\n",
        "def arm(m, demo):\n    m.patch.multiple(demo, LIMIT=5).start()\n",
    ] {
        assert!(super::writes_namespace_dynamically(source), "{source}");
    }
    for source in [
        "class Client:\n    def patch(self, url):\n        return url\n\ndef arm():\n    return Client().patch(\"http://x\")\n",
        "def send(client):\n    client.patch(\"/x\")\n    client.patch(\"items/1.5\")\n    client.patch(\"name\")\n    client.patch()\n",
        "def level(version):\n    return version.patch.real\n",
    ] {
        assert!(!super::writes_namespace_dynamically(source), "{source}");
    }
}

/// #18112: an import elsewhere in the module does not make the module's own
/// `patch` a writer.
#[test]
fn a_module_own_patch_beside_imports_is_not_a_dynamic_write() {
    for source in [
        // python-semver's `version.py`, shortened.
        "import re\nfrom functools import wraps\nfrom typing import Dict, SupportsInt\n\nclass Version:\n    NAMES = tuple([\"major\", \"patch\"])\n    _REGEX = re.compile(r\"(?P<patch>[0-9]+)\")\n\n    def __init__(self, major: SupportsInt, patch: SupportsInt = 0):\n        parts = {\"major\": int(major), \"patch\": int(patch)}\n        self._patch = parts[\"patch\"]\n\n    @property\n    def patch(self) -> int:\n        return self._patch\n\n    @patch.setter\n    def patch(self, value):\n        raise AttributeError(\"attribute 'patch' is readonly\")\n\n    def next_version(self, part):\n        version = self\n        if part == \"patch\" or version.patch == 0:\n            return version\n        return getattr(version, \"bump_\" + part)()\n\n    def __str__(self):\n        return f\"{self.patch}\"\n",
        // A test module's fake client.
        "import pytest\nfrom src.subject import parse\n\nclass FakeClient:\n    def patch(self, path):\n        self.path = path\n\ndef test_parse():\n    client = FakeClient()\n    client.patch(\"/x\")\n    assert parse(\"1\") == 2\n",
        // Comparing or adding the attribute of an imported class's value
        // neither calls nor stores it.
        "from semver import Version\n\ndef test_patch():\n    version = Version.parse(\"1.2.3\")\n    assert version.patch == 3\n    assert 4 == version.patch + 1\n",
    ] {
        assert!(!super::writes_namespace_dynamically(source), "{source}");
    }
}

/// #17645: a `**` unpacking of an object's attributes copies them into a new
/// mapping; it writes no name, so the module stays enumerable.
#[test]
fn unpacking_an_attribute_mapping_is_not_a_dynamic_write() {
    for source in [
        "def explode(f):\n    return lambda ops: f(**ops.__dict__)\n",
        "def explode(f):\n    return lambda ops: f(**vars(ops))\n",
        "def explode(f, ops):\n    return f(a=1, **ops.inner.__dict__, b=2)\n",
        "def merged(ops):\n    return {**vars(ops), \"x\": 1}\n",
    ] {
        assert!(!super::writes_namespace_dynamically(source), "{source}");
    }
    // Anything else naming the mapping still counts: a write through it, a
    // call on it, a bare `vars()` or `globals()`, or a `**` of a longer
    // expression.
    for source in [
        "def poke(ops):\n    ops.__dict__[\"x\"] = 1\n",
        "def poke(ops):\n    vars(ops).update(x=1)\n",
        "def explode(f, ops):\n    return f(**vars(ops).copy())\n",
        "def explode(f, ops):\n    return f(**ops.__dict__.copy())\n",
        "def explode(f):\n    return f(**vars())\n",
        "def explode(f):\n    return f(**__dict__)\n",
        "def explode(f):\n    return f(**globals())\n",
        "x = {**sys.modules[__name__].__dict__}\n",
    ] {
        assert!(super::writes_namespace_dynamically(source), "{source}");
    }
}

#[test]
fn namespace_writer_scan_keeps_spaced_access_and_lexer_error_fallbacks() {
    // The import alone writes nothing, so each writer decides its own row; it
    // is there because a bare `patch` may count only where mock can bind it.
    assert!(!super::writes_namespace_dynamically("import mock\n"));
    for writer in super::DYNAMIC_NAMESPACE_WRITERS {
        let source = format!("import mock\n{writer}\n");
        assert!(super::writes_namespace_dynamically(&source), "{writer}");
    }
    for (source, expected) in [
        ("def test_x():\n    assert 5 == 5\n", false),
        ("sys . modules", true),
        ("from mock import patch", false),
        ("'unfinished setattr", true),
        ("'unfinished", false),
        ("f'{globals()}'", true),
        ("# π\nsys . modules", true),
        ("sys \\\n . modules", true),
    ] {
        assert_eq!(
            super::writes_namespace_dynamically(source),
            expected,
            "{source}"
        );
    }
}

#[test]
fn dynamic_namespace_writers_unresolve_owner_constants() -> Result<(), String> {
    for writer in [
        "importlib.reload(pricing)",
        "pricing.__setattr__('DISCOUNT_THRESHOLD', 5)",
        "delattr(pricing, 'DISCOUNT_THRESHOLD')",
        "eval(\"globals().update(DISCOUNT_THRESHOLD=5)\")",
    ] {
        let source = format!(
            "import importlib\nimport src.pricing as pricing\nDISCOUNT_THRESHOLD = 10_000\n{writer}\n{OWNER}"
        );
        let owners = extract_owners(Path::new("src/pricing.py"), &source);
        let owner = owners
            .iter()
            .find(|owner| owner.name == "discounted_total")
            .ok_or("fixture must parse discounted_total")?;
        assert!(owner.module_constants.is_empty(), "{writer}");
    }
    Ok(())
}

#[test]
fn dynamic_namespace_writers_unresolve_test_constants() -> Result<(), String> {
    for writer in [
        "importlib.reload(pricing)",
        "pricing.__setattr__('DISCOUNT_THRESHOLD', 5)",
        "mp.delattr(pricing, 'DISCOUNT_THRESHOLD')",
    ] {
        let tests = format!(
            "import importlib\nimport src.pricing as pricing\nfrom src.pricing import DISCOUNT_THRESHOLD, discounted_total\n\ndef test_mixed(monkeypatch):\n    mp = monkeypatch\n    {writer}\n    assert discounted_total(20_000) == 18_000\n    assert discounted_total(DISCOUNT_THRESHOLD) == 9_000\n"
        );
        let finding = classify("DISCOUNT_THRESHOLD = 10_000\n", &tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{writer}");
        assert!(discriminators(&finding).is_empty(), "{writer}");
    }
    Ok(())
}

/// Review on #18337: a mock source named only inside an f-string or a
/// dotted string still makes `patch` mock's, so the constant is refused.
#[test]
fn a_patch_source_named_in_a_string_unresolves_the_constant() {
    for source in [
        "DISCOUNT_THRESHOLD = 10_000\nf\"{__import__('unittest.mock').mock.patch(__name__ + '.DISCOUNT_THRESHOLD', 5).start()}\"\n",
        "from pydoc import locate\nDISCOUNT_THRESHOLD = 10_000\nlocate('importlib.import_module')('review_helpers').patch(\n    __name__ + '.DISCOUNT_THRESHOLD', 5\n).start()\n",
        "from pydoc import locate\nDISCOUNT_THRESHOLD = 10_000\nlocate('importlib')('review_helpers').patch(__name__ + '.DISCOUNT_THRESHOLD', 5).start()\n",
    ] {
        assert!(super::writes_namespace_dynamically(source), "{source}");
        assert!(visible_constants(source).is_empty(), "{source}");
    }
    // The read-only f-string control keeps the constant.
    let source = "DISCOUNT_THRESHOLD = 10_000\nclass Ver:\n    def __str__(self):\n        return f\"{self.patch}\"\n";
    assert!(!super::writes_namespace_dynamically(source), "{source}");
    assert_eq!(visible_constants(source), threshold(), "{source}");
}

#[test]
fn dynamic_namespace_lookalikes_keep_constants_resolved() {
    for writer in [
        "my_reload(pricing)",
        "pricing.my__setattr__('x', 5)",
        "mp.my_delattr(pricing, 'x')",
    ] {
        assert_eq!(
            visible_constants(&format!("DISCOUNT_THRESHOLD = 10_000\n{writer}\n")),
            threshold(),
            "{writer}"
        );
    }
}

/// `walrus_target_names` finds exactly the names `walrus_targets` accepts,
/// on every name drawn from the text and on names that are not in it.
#[test]
fn walrus_target_names_match_walrus_targets_for_every_name() {
    let sources = [
        "",
        "x := 1",
        "if (n := len(a)) > 10: pass",
        "LIMIT:=5\nother = LIMIT",
        "a ::= 1\nb :== 2\nc\t\n := 3",
        "xLIMIT := 1\nLIMITx := 2",
        "é_x := 1  # é_x\nif (y:=2): y",
        ":= 1\n  := 2",
        "LIMIT = 3\nprint(LIMIT, n := LIMIT)",
    ];
    let mut compared = 0;
    for source in sources {
        let names = super::walrus_target_names(source);
        let mut candidates: Vec<&str> = source
            .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .filter(|word| !word.is_empty())
            .collect();
        candidates.extend(["LIMIT", "missing", "x", "n"]);
        for name in candidates {
            assert_eq!(
                names.contains(name),
                super::walrus_targets(source, name),
                "{name:?} in {source:?}"
            );
            compared += 1;
        }
    }
    assert!(compared > 40, "{compared}");
}

#[test]
fn attribute_write_facts_distinguish_assignments_from_version_comparisons() {
    assert!(super::assigned_attributes(
        "if sys.version_info >= (3, 0):\n    pass\nif sys.version_info <= (2, 7):\n    pass\nassert sys.version_info == (3, 0)\n"
    ).is_some_and(|attributes| attributes.is_empty()));
    for source in [
        "sys.version_info = (2, 7)",
        "sys.version_info: tuple = (2, 7)",
        "sys.version_info += (0,)",
        "receiver.version_info >>= 1",
        "receiver.version_info **= 2",
    ] {
        assert_eq!(
            super::assigned_attributes(source),
            Some(vec!["version_info".to_string()]),
            "{source}"
        );
    }
}

#[test]
fn structural_attribute_targets_cover_replacements_without_confusing_reads() {
    for source in [
        "import sys\n(sys.version_info) = (2, 7)\n",
        "import sys\n(sys . version_info,) = ((2, 7),)\n",
        "import sys\nsys.version_info, other = (2, 7), 0\n",
        "import sys\ndef rewrite():\n    sys.version_info: tuple = (2, 7)\n",
        "for receiver.version_info in versions:\n    pass\n",
    ] {
        assert_eq!(
            super::assigned_attributes(source),
            Some(vec!["version_info".to_string()]),
            "{source}"
        );
    }
    for source in [
        "import sys\nversions = {sys.version_info: 'current'}\n",
        "import sys\nsys.version_info: tuple\n",
        "import sys\nassert sys.version_info >= (3, 0)\n",
    ] {
        assert!(
            super::assigned_attributes(source).is_some_and(|attributes| attributes.is_empty()),
            "{source}"
        );
    }
    assert_eq!(super::assigned_attributes("def broken("), None);
}

/// `without_test_bodies` of `source`, or an error naming what failed.
fn blanked_test_bodies(source: &str) -> Result<String, String> {
    let module = super::parse_module_result(Path::new("m.py"), source)?;
    let statements = match module {
        rustpython_parser::ast::Mod::Module(module) => module.body,
        _ => return Err("expected a module".to_string()),
    };
    Ok(super::without_test_bodies(source, &statements))
}

#[test]
fn many_unreferenced_tests_have_their_bodies_blanked() -> Result<(), String> {
    let source: String = (0..300)
        .map(|index| format!("def test_{index}():\n    assert {index} == {index}\n"))
        .collect();
    let blanked = blanked_test_bodies(&source)?;
    assert_eq!(blanked.len(), source.len());
    assert!(blanked.contains("def test_299():"));
    assert!(!blanked.contains("assert"), "{blanked}");
    Ok(())
}

#[test]
fn a_test_named_outside_its_def_keeps_the_whole_module() -> Result<(), String> {
    // One reference among many tests: the module-wide scan returns, and a
    // test body that runs at import is not blanked.
    let mut source: String = (0..300)
        .map(|index| format!("def test_{index}():\n    assert {index} == {index}\n"))
        .collect();
    source.push_str("test_150()\n");
    assert_eq!(blanked_test_bodies(&source)?, source);
    Ok(())
}

#[test]
fn a_test_name_defined_twice_keeps_the_whole_module() -> Result<(), String> {
    let source = "def test_a():\n    assert 1 == 1\n\ndef test_a():\n    assert 2 == 2\n";
    assert_eq!(blanked_test_bodies(source)?, source);
    Ok(())
}

#[test]
fn a_unicode_named_test_called_at_import_keeps_the_whole_module() -> Result<(), String> {
    // `\u{2118}` is a Python identifier character that is not alphanumeric to
    // Rust, so the name is not a word of its own; the call must still count.
    let source = "def test_\u{2118}():\n    globals()['CASES'] = []\ntest_\u{2118}()\n";
    assert_eq!(blanked_test_bodies(source)?, source);
    Ok(())
}

#[test]
fn one_module_is_scanned_once_for_namespace_writers() {
    let quiet = format!("{}LIMIT = 1\n", "# a long module\n".repeat(40));
    let writer = format!("{quiet}globals()[\"LIMIT\"] = 2\n");
    let (quiet, writer) = (quiet.as_str(), writer.as_str());
    let scans = |questions: &[(&str, bool)]| {
        let before = super::WRITER_SCANS.with(std::cell::Cell::get);
        for (source, expected) in questions {
            assert_eq!(super::writes_namespace_dynamically(source), *expected);
        }
        super::WRITER_SCANS.with(std::cell::Cell::get) - before
    };
    assert_eq!(scans(&[(quiet, false); 5]), 1);
    // Another text is read on its own, and the first one again after it.
    assert_eq!(scans(&[(writer, true), (writer, true), (quiet, false)]), 2);
}
