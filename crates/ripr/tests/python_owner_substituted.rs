//! A test body that replaces the changed owner asserts on the stand-in
//! (#17969, RIPR-SPEC-0238).
//!
//! `a.make = MagicMock(return_value=6)` then `assert a.make(2) == 6` never
//! runs the real `Maker.make`. The `mocked_module` limit read `patch(...)` and
//! `monkeypatch.setattr(...)` only, so attribute assignment, builtin
//! `setattr`, a `__dict__` store, a renamed `patch` and a `MonkeyPatch`
//! context kept `exposed`. A body that leaves the owner alone keeps it.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

const SOURCE: &str = "class Maker:\n    def make(self, n):\n        return n * 4\n\n\ndef price(n):\n    return n * 4\n";
const METHOD_DIFF: &str = "diff --git a/src/m.py b/src/m.py
--- a/src/m.py
+++ b/src/m.py
@@ -1,3 +1,3 @@
 class Maker:
     def make(self, n):
-        return n * 3
+        return n * 4
";
const FUNCTION_DIFF: &str = "diff --git a/src/m.py b/src/m.py
--- a/src/m.py
+++ b/src/m.py
@@ -6,2 +6,2 @@
 def price(n):
-    return n * 3
+    return n * 4
";

fn classes_for(label: &str, source: &str, diff: &str, test: &str) -> Result<Vec<String>, String> {
    report_for(label, source, diff, test).map(|(classes, _)| classes)
}

/// The finding classes and the raw JSON report.
fn report_for(
    label: &str,
    source: &str,
    diff: &str,
    test: &str,
) -> Result<(Vec<String>, String), String> {
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-py-owner-substituted-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir src: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir tests: {error}"))?;
    let files = [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        (
            "pyproject.toml",
            "[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
        ),
        ("src/m.py", source),
        ("tests/test_m.py", test),
        ("change.diff", diff),
    ];
    for (path, text) in files {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let classes = finding_classes(&root);
    let _ = fs::remove_dir_all(&root);
    classes
}

/// The class of every finding, from the JSON report.
fn finding_classes(root: &Path) -> Result<(Vec<String>, String), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let report: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("parse check JSON: {error}\n{stdout}"))?;
    let findings = report
        .get("findings")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| format!("no findings array:\n{stdout}"))?;
    let classes = findings
        .iter()
        .filter_map(|finding| finding.get("classification"))
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect();
    Ok((classes, stdout))
}

/// In each test the asserted call runs a stand-in, so native pytest passes
/// on the old and on the new owner.
#[test]
fn a_body_that_replaces_the_owner_is_not_credited() -> Result<(), String> {
    let cases = [
        (
            "instance-attribute-mock",
            METHOD_DIFF,
            "from unittest.mock import MagicMock\nfrom m import Maker\n\n\ndef test_p():\n    a = Maker()\n    a.make = MagicMock(return_value=6)\n    assert a.make(2) == 6\n",
        ),
        (
            "instance-attribute-lambda",
            METHOD_DIFF,
            "from m import Maker\n\n\ndef test_p():\n    a = Maker()\n    a.make = lambda n: 6\n    assert a.make(2) == 6\n",
        ),
        (
            "builtin-setattr",
            METHOD_DIFF,
            "from m import Maker\n\n\ndef test_p():\n    a = Maker()\n    setattr(a, \"make\", lambda n: 6)\n    assert a.make(2) == 6\n",
        ),
        (
            "dunder-setattr",
            METHOD_DIFF,
            "from m import Maker\n\n\ndef test_p():\n    a = Maker()\n    a.__setattr__(\"make\", lambda n: 6)\n    assert a.make(2) == 6\n",
        ),
        (
            "instance-dict-store",
            METHOD_DIFF,
            "from m import Maker\n\n\ndef test_p():\n    a = Maker()\n    a.__dict__[\"make\"] = lambda n: 6\n    assert a.make(2) == 6\n",
        ),
        (
            "monkeypatch-context",
            METHOD_DIFF,
            "import pytest\nfrom m import Maker\n\n\ndef test_p():\n    with pytest.MonkeyPatch.context() as mp:\n        mp.setattr(Maker, \"make\", lambda self, n: 6)\n        assert Maker().make(2) == 6\n",
        ),
        (
            "module-attribute",
            FUNCTION_DIFF,
            "import m\n\n\ndef test_p():\n    old = m.price\n    m.price = lambda n: 6\n    try:\n        assert m.price(2) == 6\n    finally:\n        m.price = old\n",
        ),
        (
            "module-setattr",
            FUNCTION_DIFF,
            "import m\n\n\ndef test_p():\n    old = m.price\n    setattr(m, \"price\", lambda n: 6)\n    try:\n        assert m.price(2) == 6\n    finally:\n        m.price = old\n",
        ),
        (
            "module-dict-store",
            FUNCTION_DIFF,
            "import m\n\n\ndef test_p():\n    old = m.price\n    m.__dict__[\"price\"] = lambda n: 6\n    try:\n        assert m.price(2) == 6\n    finally:\n        m.price = old\n",
        ),
        (
            "renamed-patch",
            FUNCTION_DIFF,
            "from unittest.mock import patch as fake\n\nimport m\n\n\ndef test_p():\n    with fake(\"m.price\", return_value=6):\n        assert m.price(2) == 6\n",
        ),
        (
            "renamed-patch-object-on-a-method",
            METHOD_DIFF,
            "from unittest.mock import patch as fake\n\nfrom m import Maker\n\n\ndef test_p():\n    with fake.object(Maker, \"make\", return_value=6):\n        assert Maker().make(2) == 6\n",
        ),
    ];
    for (label, diff, test) in cases {
        let classes = classes_for(label, SOURCE, diff, test)?;
        if classes.is_empty() || classes.iter().any(|class| class == "exposed") {
            return Err(format!(
                "{label}: the asserted call runs a stand-in, not the changed owner; \
                 expected a finding that is not exposed, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// Controls: the body leaves the owner in place. Each native run passes on
/// the old owner and stops passing on the new one.
#[test]
fn a_body_that_leaves_the_owner_in_place_keeps_its_credit() -> Result<(), String> {
    let cases = [
        (
            "plain-call",
            METHOD_DIFF,
            "from m import Maker\n\n\ndef test_p():\n    a = Maker()\n    assert a.make(2) == 6\n",
        ),
        (
            "other-attribute-assigned",
            METHOD_DIFF,
            "from m import Maker\n\n\ndef test_p():\n    a = Maker()\n    a.label = \"x\"\n    assert a.make(2) == 6\n",
        ),
        (
            "data-attribute-named-like-the-function",
            FUNCTION_DIFF,
            "from types import SimpleNamespace\n\nfrom m import price\n\n\ndef test_p():\n    item = SimpleNamespace()\n    item.price = 3\n    assert price(2) == 6\n",
        ),
        (
            "setattr-on-a-data-object",
            FUNCTION_DIFF,
            "from types import SimpleNamespace\n\nfrom m import price\n\n\ndef test_p():\n    item = SimpleNamespace()\n    setattr(item, \"price\", 3)\n    assert price(2) == 6\n",
        ),
        (
            "dunder-setattr-on-a-data-object",
            FUNCTION_DIFF,
            "from types import SimpleNamespace\n\nfrom m import price\n\n\ndef test_p():\n    item = SimpleNamespace()\n    item.__setattr__(\"price\", 3)\n    assert price(2) == 6\n",
        ),
        (
            "dict-store-on-a-data-object",
            FUNCTION_DIFF,
            "from types import SimpleNamespace\n\nfrom m import price\n\n\ndef test_p():\n    item = SimpleNamespace()\n    item.__dict__[\"price\"] = 3\n    assert price(2) == 6\n",
        ),
        (
            "another-test-replaces-the-owner",
            FUNCTION_DIFF,
            "import m\nfrom m import price\n\n\ndef test_real():\n    assert price(2) == 6\n\n\ndef test_stub():\n    old = m.price\n    m.price = lambda n: 7\n    try:\n        assert m.price(2) == 7\n    finally:\n        m.price = old\n",
        ),
        (
            "owner-name-compared-not-assigned",
            METHOD_DIFF,
            "from m import Maker\n\n\ndef test_p():\n    a = Maker()\n    assert a.make == a.make\n    assert a.make(2) == 6\n",
        ),
    ];
    for (label, diff, test) in cases {
        let classes = classes_for(label, SOURCE, diff, test)?;
        if classes != ["exposed"] {
            return Err(format!(
                "{label}: the test runs the changed owner and pins its result; \
                 expected one exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// The replaced method is asserted through an effect or an error, where the
/// bound-receiver guard does not look; the limit names the stand-in.
#[test]
fn a_replaced_method_is_not_credited_through_an_effect_or_an_error() -> Result<(), String> {
    let effect = "class Meter:\n    def __init__(self):\n        self.v = 0\n\n    def make(self, n):\n        self.v = n * 4\n";
    let effect_diff = "diff --git a/src/m.py b/src/m.py
--- a/src/m.py
+++ b/src/m.py
@@ -4,3 +4,3 @@

     def make(self, n):
-        self.v = n * 3
+        self.v = n * 4
";
    let error = "class Gate:\n    def make(self, n):\n        if n > 5:\n            raise ValueError(\"b\")\n        return n\n";
    let error_diff = "diff --git a/src/m.py b/src/m.py
--- a/src/m.py
+++ b/src/m.py
@@ -2,4 +2,4 @@
     def make(self, n):
         if n > 5:
-            raise ValueError(\"a\")
+            raise ValueError(\"b\")
         return n
";
    let cases = [
        (
            "effect-through-a-stand-in",
            effect,
            effect_diff,
            "from m import Meter\n\n\ndef test_p():\n    a = Meter()\n    a.make = lambda n: setattr(a, \"v\", 6)\n    a.make(2)\n    assert a.v == 6\n",
        ),
        (
            "error-from-a-stand-in",
            error,
            error_diff,
            "import pytest\nfrom m import Gate\n\n\ndef boom(n):\n    raise ValueError(\"b\")\n\n\ndef test_p():\n    a = Gate()\n    a.make = boom\n    with pytest.raises(ValueError, match=\"^b$\"):\n        a.make(9)\n",
        ),
    ];
    for (label, source, diff, test) in cases {
        let (classes, report) = report_for(label, source, diff, test)?;
        if classes != ["static_unknown"] || !report.contains("mocked_module") {
            return Err(format!(
                "{label}: the asserted effect or error comes from a stand-in; expected \
                 the mocked_module limit, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// Control: assigning to a property runs its setter, which is the changed
/// owner; native pytest passes on the old setter and stops passing on the
/// new one. The finding keeps its `decorator_indirection` limit and is not
/// described as a mocked owner.
#[test]
fn an_assignment_that_runs_a_property_setter_is_not_called_a_mock() -> Result<(), String> {
    let source = "class Box:\n    def __init__(self):\n        self._size = 0\n\n    @property\n    def size(self):\n        return self._size\n\n    @size.setter\n    def size(self, n):\n        self._size = n * 4\n";
    let diff = "diff --git a/src/m.py b/src/m.py
--- a/src/m.py
+++ b/src/m.py
@@ -9,3 +9,3 @@
     @size.setter
     def size(self, n):
-        self._size = n * 3
+        self._size = n * 4
";
    let test = "from m import Box\n\n\ndef test_p():\n    box = Box()\n    box.size = 2\n    assert box._size == 6\n";
    let (classes, report) = report_for("property-setter", source, diff, test)?;
    if classes != ["static_unknown"]
        || !report.contains("decorator_indirection")
        || report.contains("mocked_module")
    {
        return Err(format!(
            "property-setter: the assignment runs the changed setter; expected the \
             decorator_indirection limit and no mocked_module limit, got {classes:?}\n{report}"
        ));
    }
    Ok(())
}
