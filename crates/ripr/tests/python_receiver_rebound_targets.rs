//! A local the test binds to `Class(...)` is the owner's receiver only while
//! that plain assignment is its one binding (#17878, RIPR-SPEC-0238). The
//! line count behind the rule saw only lines that start with `name =`, so a
//! tuple, chained, starred, bracketed, annotated or `;`-separated target
//! rebound the name unseen: `v.bump_pre("")` then ran another class's method
//! and the changed one read `exposed` on a test that passes before and after
//! the edit. Each rebinding form stays `weakly_exposed`; a receiver that is
//! only named in values keeps `exposed`.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SERIAL: AtomicU64 = AtomicU64::new(0);

const SOURCE: &str = "class Version:
    def __init__(self, patch, pre=None):
        self.patch = patch
        self.pre = pre

    def __eq__(self, other):
        return (self.patch, self.pre) == (other.patch, other.pre)

    def bump_pre(self, token):
        return Version(self.patch, \"2\")


class Legacy:
    def __init__(self, inner):
        self.inner = inner

    def bump_pre(self, token):
        return Version(9, \"1\")


def pair():
    return Legacy(None), 1
";

const DIFF: &str = "diff --git a/src/version.py b/src/version.py
--- a/src/version.py
+++ b/src/version.py
@@ -7,4 +7,4 @@
         return (self.patch, self.pre) == (other.patch, other.pre)

     def bump_pre(self, token):
-        return Version(self.patch, \"1\")
+        return Version(self.patch, \"2\")
";

const TEST_HEAD: &str = "from src.version import Legacy, Version, pair


def make_legacy():
    return Legacy(None)


def test_bump_pre():
    v = Version(5)
";

fn workspace(label: &str, test_tail: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-py-receiver-rebound-{label}-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|error| format!("mkdir src: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir tests: {error}"))?;
    let test = format!("{TEST_HEAD}{test_tail}");
    let files = [
        ("ripr.toml", "[languages]\nenabled = [\"python\"]\n"),
        ("src/__init__.py", ""),
        ("tests/__init__.py", ""),
        ("src/version.py", SOURCE),
        ("tests/test_version.py", test.as_str()),
        ("change.diff", DIFF),
    ];
    for (path, text) in files {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    Ok(root)
}

/// The class of every finding, from the JSON report.
fn finding_classes(root: &Path) -> Result<Vec<String>, String> {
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
    Ok(findings
        .iter()
        .filter_map(|finding| finding.get("classification"))
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect())
}

fn classes_for(label: &str, test_tail: &str) -> Result<Vec<String>, String> {
    let root = workspace(label, test_tail)?;
    let classes = finding_classes(&root);
    let _ = fs::remove_dir_all(&root);
    classes
}

/// Each tail rebinds `v` to a `Legacy` after `v = Version(5)`, so the
/// asserted call runs `Legacy.bump_pre`. Native Python passes on the old and
/// the new `Version.bump_pre` for every one.
#[test]
fn a_receiver_rebound_by_another_target_form_is_not_bound_once() -> Result<(), String> {
    // The same assertion as the controls below: the two differ only by the
    // rebinding. `Legacy.bump_pre` returns pre "1" on both sides of the edit.
    let assertion = "    assert v.bump_pre(\"\").pre == \"1\"\n";
    let rebindings = [
        (
            "tuple-swap",
            "    old = make_legacy()\n    v, old = old, v\n",
        ),
        ("chained", "    w = v = make_legacy()\n"),
        ("semicolon", "    w = 1; v = make_legacy()\n"),
        ("starred", "    *rest, v = [1, make_legacy()]\n"),
        ("tuple-call", "    v, n = pair()\n"),
        ("bracketed", "    [v, n] = pair()\n"),
        ("annotated", "    v: Legacy = make_legacy()\n"),
    ];
    for (label, rebinding) in rebindings {
        let classes = classes_for(label, &format!("{rebinding}{assertion}"))?;
        if classes != ["weakly_exposed"] {
            return Err(format!(
                "{label}: `v` is rebound before the call, so the changed method never runs; \
                 expected one weakly_exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// Controls: `v` keeps its one binding, the call runs the changed method and
/// the assertion reads the changed field. Native Python passes on the old
/// `Version.bump_pre` and stops passing on the new one.
#[test]
fn a_receiver_named_only_in_values_keeps_its_one_binding() -> Result<(), String> {
    let assertion = "    assert v.bump_pre(\"\").pre == \"1\"\n";
    let uses = [
        ("plain", ""),
        (
            "tuple-value",
            "    old = make_legacy()\n    both = v, old\n    first, second = old, v\n",
        ),
        (
            "argument-and-index",
            "    print(v, 1)\n    seen = {}\n    seen[v.patch] = 1\n",
        ),
        ("other-chained", "    w = u = make_legacy()\n"),
    ];
    for (label, used) in uses {
        let classes = classes_for(label, &format!("{used}{assertion}"))?;
        if classes != ["exposed"] {
            return Err(format!(
                "{label}: `v` is bound once and the assertion reads the changed field; \
                 expected one exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// A test that builds the class into `v` again still calls the changed method
/// on every path (#20533): each binding is a construction of `Version`.
#[test]
fn a_receiver_rebuilt_from_the_same_class_stays_bound() -> Result<(), String> {
    let assertion = "    assert v.bump_pre(\"\").pre == \"1\"\n";
    let classes = classes_for("rebuilt", &format!("    v = Version(6)\n{assertion}"))?;
    if classes != ["exposed"] {
        return Err(format!(
            "both bindings of `v` construct `Version`; expected one exposed finding, got {classes:?}"
        ));
    }
    Ok(())
}

/// A second binding that may leave `v` holding something else keeps the
/// finding weak (#20533).
#[test]
fn a_receiver_rebuilt_elsewhere_or_from_another_value_stays_weak() -> Result<(), String> {
    let assertion = "    assert v.bump_pre(\"\").pre == \"1\"\n";
    let rebindings = [
        ("other-class", "    v = Legacy(None)\n"),
        ("factory", "    v = make_legacy()\n"),
        ("conditional", "    v = Version(6) if v else Legacy(None)\n"),
        ("branch", "    if v.patch:\n        v = Version(6)\n"),
        ("walrus", "    (v := Legacy(None))\n"),
        (
            "class-rebound",
            "    Version = make_legacy\n    v = Version()\n",
        ),
        (
            "nonlocal-second-name",
            "    other = 0\n    def swap():\n        nonlocal other, v\n        v = Legacy(None)\n    swap()\n",
        ),
    ];
    for (label, rebinding) in rebindings {
        let classes = classes_for(label, &format!("{rebinding}{assertion}"))?;
        if classes != ["weakly_exposed"] {
            return Err(format!(
                "{label}: `v` is not certainly a `Version`; expected one weakly_exposed finding, \
                 got {classes:?}"
            ));
        }
    }
    // Following the whole test shows that `v` is a `Version` here.
    for (label, rebinding) in [
        ("loop", "    for n in (6, 7):\n        v = Version(n)\n"),
        ("joined-line", "    w = 1; v = Version(6)\n"),
        ("parenthesized", "    (v) = Version(6)\n"),
    ] {
        let classes = classes_for(label, &format!("{rebinding}{assertion}"))?;
        if classes != ["exposed"] {
            return Err(format!(
                "{label}: `v` is a `Version`; expected one exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

const COUNTER_SOURCE: &str = "class Version:
    def __init__(self):
        self.total = 0

    def add(self, amount):
        self.total += amount * 2
";

const COUNTER_DIFF: &str = "diff --git a/src/version.py b/src/version.py
--- a/src/version.py
+++ b/src/version.py
@@ -3,4 +3,4 @@
         self.total = 0

     def add(self, amount):
-        self.total += amount
+        self.total += amount * 2
";

fn counter_classes(label: &str, test_body: &str) -> Result<Vec<String>, String> {
    classes_of(label, COUNTER_SOURCE, COUNTER_DIFF, test_body)
}

/// The finding classes for `test_body` against another `source` and `diff`.
fn classes_of(
    label: &str,
    source: &str,
    diff: &str,
    test_body: &str,
) -> Result<Vec<String>, String> {
    let root = workspace(label, "    assert v\n")?;
    let test = format!("from src.version import Version\n\n\ndef test_add():\n{test_body}");
    for (path, text) in [
        ("src/version.py", source),
        ("tests/test_version.py", test.as_str()),
        ("change.diff", diff),
    ] {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    let classes = finding_classes(&root);
    let _ = fs::remove_dir_all(&root);
    classes
}

/// A rebuilt local is the class at every call but not one instance (#20533):
/// state asserted on a fresh instance is not what the earlier call wrote.
/// Native Python passes each rebuilt body on the old and the new `add`.
#[test]
fn state_read_from_a_rebuilt_receiver_is_not_the_calls_effect() -> Result<(), String> {
    // Control: one instance, called then read.
    let single = counter_classes(
        "state-single",
        "    v = Version()\n    v.add(5)\n    assert v.total == 5\n",
    )?;
    if single != ["exposed"] {
        return Err(format!(
            "control: one instance is called and read; expected exposed, got {single:?}"
        ));
    }
    let rebuilt = [
        (
            "state-rebuilt",
            "    v = Version()\n    v.add(5)\n    v = Version()\n    assert v.total == 0\n",
        ),
        (
            "state-rebuilt-one-line",
            "    v = Version(); v.add(5); v = Version()\n    assert v.total == 0\n",
        ),
        (
            "state-rebuilt-loose-first",
            "    v = Version()\n    v.add(5)\n    assert v.total > 0\n    v = Version()\n    assert v.total == 0\n",
        ),
    ];
    for (label, body) in rebuilt {
        let classes = counter_classes(label, body)?;
        if classes != ["weakly_exposed"] {
            return Err(format!(
                "{label}: the asserted instance never ran `add`; expected one weakly_exposed \
                 finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// A changed print or collaborator call cannot reach the call's result. The
/// gate that withholds result credit asks whether the test calls the owner,
/// and must count a call on a rebuilt receiver as one (#20533): each rebuilt
/// body reads as its one-binding control does. Native Python passes every
/// body on the old and the new source.
#[test]
fn an_effect_the_result_cannot_read_stays_weak_behind_a_rebuilt_receiver() -> Result<(), String> {
    let print_source =
        "class Version:\n    def show(self, x):\n        print(x * 2)\n        return 1\n";
    let print_diff = "diff --git a/src/version.py b/src/version.py
--- a/src/version.py
+++ b/src/version.py
@@ -1,4 +1,4 @@
 class Version:
     def show(self, x):
-        print(x)
+        print(x * 2)
         return 1
";
    let sink_source = "class Version:\n    def show(self, x, sink):\n        sink.append(x * 2)\n        return 1\n";
    let sink_diff = "diff --git a/src/version.py b/src/version.py
--- a/src/version.py
+++ b/src/version.py
@@ -1,4 +1,4 @@
 class Version:
     def show(self, x, sink):
-        sink.append(x)
+        sink.append(x * 2)
         return 1
";
    let cases = [
        (
            "print-single",
            print_source,
            print_diff,
            "    v = Version()\n    assert v.show(5) == 1\n",
        ),
        (
            "print-rebuilt",
            print_source,
            print_diff,
            "    v = Version()\n    v = Version()\n    assert v.show(5) == 1\n",
        ),
        (
            "print-rebuilt-result-local",
            print_source,
            print_diff,
            "    v = Version()\n    v = Version()\n    r = v.show(5)\n    assert r == 1\n",
        ),
        (
            "sink-single",
            sink_source,
            sink_diff,
            "    v = Version()\n    assert v.show(5, []) == 1\n",
        ),
        (
            "sink-rebuilt",
            sink_source,
            sink_diff,
            "    v = Version()\n    v = Version()\n    assert v.show(5, []) == 1\n",
        ),
    ];
    for (label, source, diff, body) in cases {
        let classes = classes_of(label, source, diff, body)?;
        if classes != ["weakly_exposed"] {
            return Err(format!(
                "{label}: the result cannot read the changed effect; expected one \
                 weakly_exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// A field store the returned value never reads is not observed by a result
/// assertion. A rebuilt receiver reads as its one-binding control does
/// (#20533), also when the first instance was called before the rebuild:
/// nothing reads that instance again. Native Python passes every body on the
/// old and the new source.
#[test]
fn an_unread_field_store_stays_weak_behind_a_rebuilt_receiver() -> Result<(), String> {
    let source = "class Version:
    def __init__(self):
        self.total = 0

    def add(self, amount, weight=1):
        self.total += weight
        return amount
";
    let diff = "diff --git a/src/version.py b/src/version.py
--- a/src/version.py
+++ b/src/version.py
@@ -3,5 +3,5 @@
         self.total = 0

     def add(self, amount, weight=1):
-        self.total += 1
+        self.total += weight
         return amount
";
    let assertion = "    assert v.add(5, weight=9) == 5\n";
    let cases = [
        ("store-single", "    v = Version()\n"),
        ("store-rebuilt", "    v = Version()\n    v = Version()\n"),
        (
            "store-rebuilt-first-called",
            "    v = Version()\n    v.add(1)\n    v = Version()\n",
        ),
    ];
    for (label, setup) in cases {
        let classes = classes_of(label, source, diff, &format!("{setup}{assertion}"))?;
        if classes != ["weakly_exposed"] {
            return Err(format!(
                "{label}: the result never reads the stored field; expected one weakly_exposed \
                 finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// A rebuild after the owner call is not a read of what the call received
/// (#20533): a changed collaborator call on an argument taken from the first
/// instance stays unread, as it does without the rebuild or with another
/// local built instead. Native Python passes every body on both versions.
#[test]
fn a_rebuild_after_the_call_is_not_a_read_of_its_argument() -> Result<(), String> {
    let source = "class Version:
    def __init__(self):
        self.log = []

    def show(self, log, x):
        log.append(x * 2)
        return 1
";
    let diff = "diff --git a/src/version.py b/src/version.py
--- a/src/version.py
+++ b/src/version.py
@@ -3,5 +3,5 @@
         self.log = []

     def show(self, log, x):
-        log.append(x)
+        log.append(x * 2)
         return 1
";
    let call = "    v = Version()\n    assert v.show(v.log, 5) == 1\n";
    for (label, tail) in [
        ("argument-single", ""),
        ("argument-other-local", "    w = Version()\n"),
        ("argument-rebuilt-after", "    v = Version()\n"),
        (
            "argument-rebuilt-after-then-read",
            "    v = Version(); assert v is not None\n",
        ),
        (
            "argument-other-local-then-read",
            "    w = Version(); assert w is not None\n",
        ),
        (
            "argument-rebuilt-after-parenthesized",
            "    (v) = Version()\n    assert v is not None\n",
        ),
    ] {
        let classes = classes_of(label, source, diff, &format!("{call}{tail}"))?;
        if classes != ["weakly_exposed"] {
            return Err(format!(
                "{label}: nothing reads the log the call appended to; expected one \
                 weakly_exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// The unread-store gate (#17962) counts a call on a rebuilt receiver as an
/// owner call (#20533): a store into an object the test never reads again
/// stays weak whether the receiver is built once or twice before the call.
#[test]
fn a_store_into_an_unread_argument_stays_weak_behind_a_rebuilt_receiver() -> Result<(), String> {
    let source = "class Version:
    def put(self, o, n):
        o['a'] = n + 1
        return n
";
    let diff = "diff --git a/src/version.py b/src/version.py
--- a/src/version.py
+++ b/src/version.py
@@ -1,4 +1,4 @@
 class Version:
     def put(self, o, n):
-        o['a'] = n
+        o['a'] = n + 1
         return n
";
    let assertion = "    assert v.put({}, 3) == 3\n";
    for (label, setup) in [
        ("unread-store-single", "    v = Version()\n"),
        (
            "unread-store-rebuilt",
            "    v = Version()\n    v = Version()\n",
        ),
    ] {
        let classes = classes_of(label, source, diff, &format!("{setup}{assertion}"))?;
        if classes != ["weakly_exposed"] {
            return Err(format!(
                "{label}: the result never carries the stored value; expected one \
                 weakly_exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}

/// A keyword argument on its own line is not an assignment: a collaborator
/// the test reads after the call keeps its credit with one binding (#20533
/// review control; the test fails on the old `log.append(x)`).
#[test]
fn a_read_of_the_argument_after_the_call_keeps_credit() -> Result<(), String> {
    let source = "class Version:
    def __init__(self):
        self.log = []

    def show(self, log, x):
        log.append(x * 2)
        return 1
";
    let diff = "diff --git a/src/version.py b/src/version.py
--- a/src/version.py
+++ b/src/version.py
@@ -3,5 +3,5 @@
         self.log = []

     def show(self, log, x):
-        log.append(x)
+        log.append(x * 2)
         return 1
";
    let body = "    v = Version()\n    log = []\n    assert v.show(log, 5) == 1\n    d = dict(\n        log=1)\n    assert log == [10]\n";
    let classes = classes_of("argument-read-after", source, diff, body)?;
    if classes != ["exposed"] {
        return Err(format!(
            "the test reads the appended value after the call; expected one exposed \
             finding, got {classes:?}"
        ));
    }
    Ok(())
}

/// A change to what the owner appends to its own container, with a result
/// assertion that cannot see it, reads alike however the receiver is rebuilt
/// (#20533): the readers that scan the test's lines for a binding of the
/// receiver must see each one. Native Python passes every body on both
/// versions.
#[test]
fn an_unread_container_append_stays_weak_however_the_receiver_is_rebuilt() -> Result<(), String> {
    let source = "class Version:
    def __init__(self):
        self.log = []

    def add(self, x):
        self.log.append(x + 1)
        return x
";
    let diff = "diff --git a/src/version.py b/src/version.py
--- a/src/version.py
+++ b/src/version.py
@@ -3,5 +3,5 @@
         self.log = []

     def add(self, x):
-        self.log.append(x)
+        self.log.append(x + 1)
         return x
";
    for (label, body) in [
        (
            "append-single",
            "    v = Version()\n    assert v.add(5) == 5\n",
        ),
        (
            "append-other-local",
            "    v = Version()\n    assert v.add(5) == 5; w = Version()\n",
        ),
        (
            "append-rebuilt-plain",
            "    v = Version()\n    v = Version()\n    assert v.add(5) == 5\n",
        ),
        (
            "append-rebuilt-after",
            "    v = Version()\n    assert v.add(5) == 5\n    v = Version()\n",
        ),
        (
            "append-rebuilt-joined",
            "    v = Version()\n    assert v.add(5) == 5; v = Version()\n",
        ),
        (
            "append-rebuilt-one-line",
            "    v = Version(); v = Version()\n    assert v.add(5) == 5\n",
        ),
        (
            "append-rebuilt-parenthesized",
            "    v = Version()\n    (v) = Version()\n    assert v.add(5) == 5\n",
        ),
        (
            "append-rebuilt-parenthesized-with-look-alike",
            "    v = Version()\n    assert v.add(5) == 5\n    (v) = Version()\n    \"\"\"\n    v = Version()\n    \"\"\"\n",
        ),
        (
            "append-rebuilt-continued-with-look-alike",
            "    v = Version()\n    assert v.add(5) == 5\n    v \\\n        = Version()\n    d = dict(\n        v=1)\n",
        ),
        (
            "append-rebuilt-parenthesized-over-lines-with-look-alike",
            "    v = Version()\n    assert v.add(5) == 5\n    (\n        v\n    ) = Version()\n    d = dict(\n        v=1)\n",
        ),
        (
            "append-rebuilt-after-form-feed-with-look-alike",
            "    v = Version()\n    assert v.add(5) == 5\n\x0c    (v) = Version()\n    d = dict(\n        v=1)\n",
        ),
        (
            "append-rebuilt-after-bare-carriage-return-with-look-alike",
            "    v = Version()\n    assert v.add(5) == 5\n    x = 1\r    v = Version()\n    d = dict(\n        v=1)\n",
        ),
        (
            "append-rebuilt-between-calls",
            "    v = Version()\n    v.add(5); v = Version()\n    assert v.add(5) == 5\n",
        ),
    ] {
        let classes = classes_of(label, source, diff, body)?;
        if classes != ["weakly_exposed"] {
            return Err(format!(
                "{label}: the result never carries the appended value; expected one \
                 weakly_exposed finding, got {classes:?}"
            ));
        }
    }
    Ok(())
}
