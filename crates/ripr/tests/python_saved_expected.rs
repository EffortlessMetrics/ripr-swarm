//! Public-API cases for an expected value saved from a call of the same
//! method on an instance of a workspace class (#21738).
//!
//! Both sides of such a comparison run the changed code, so the test passes
//! before and after the change. Each case has a control that keeps credit.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-python-saved-expected-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One hunk between the common head and tail of the two sources.
fn diff(old: &str, new: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &old[head..old.len() - tail];
    let added = &new[head..new.len() - tail];
    let body: String = removed
        .iter()
        .map(|line| format!("-{line}\n"))
        .chain(added.iter().map(|line| format!("+{line}\n")))
        .collect();
    let start = |count: usize| if count == 0 { head } else { head + 1 };
    format!(
        "diff --git a/size.py b/size.py\n--- a/size.py\n+++ b/size.py\n@@ -{},{} +{},{} @@\n{body}",
        start(removed.len()),
        removed.len(),
        start(added.len()),
        added.len()
    )
}

/// The findings for the edit `old` -> `new` of `size.py` under one test body.
fn findings(old: &str, new: &str, test: &str) -> Result<Vec<Value>, String> {
    let scratch = Scratch::create()?;
    scratch.write("size.py", new)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write("tests/test_size.py", &format!("import pytest\n{test}"))?;
    scratch.write("change.diff", &diff(old, new))?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| "missing findings".to_string())
}

/// The finding on the changed line holding `text`.
fn finding(old: &str, new: &str, text: &str, test: &str) -> Result<Value, String> {
    let line = new
        .lines()
        .position(|line| line.contains(text))
        .map(|at| at + 1)
        .ok_or("the new source must hold the changed line")?;
    findings(old, new, test)?
        .into_iter()
        .find(|finding| finding["probe"]["line"].as_u64() == Some(line as u64))
        .ok_or_else(|| format!("no finding on line {line}"))
}

const OLD: &str = "class Kit:\n    def __init__(self, cap=0):\n        self.cap = cap\n        self.log = []\n\n    def size(self):\n        return self.cap + 1\n\n\nclass Other:\n    def count(self):\n        return 2\n";
const NEW: &str = "class Kit:\n    def __init__(self, cap=0):\n        self.cap = cap\n        self.log = []\n\n    def size(self):\n        return self.cap + 2\n\n\nclass Other:\n    def count(self):\n        return 2\n";

fn class_of(test: &str) -> Result<String, String> {
    module_class(&format!("from size import Kit, Other\n\n\n{test}"))
}

/// The class of the changed line under a whole test module.
fn module_class(module: &str) -> Result<String, String> {
    let finding = finding(OLD, NEW, "self.cap + 2", module)?;
    Ok(finding["classification"].as_str().unwrap_or("").to_string())
}

/// The expected value runs the changed method too (#21738).
#[test]
fn an_expected_value_from_the_same_method_is_not_credited() -> Result<(), String> {
    for test in [
        // A local saved from the same call on the same instance.
        "def test_size():\n    k = Kit()\n    expected = k.size()\n    assert k.size() == expected\n",
        // The other instance, and a receiver constructed inline.
        "def test_size():\n    k = Kit()\n    j = Kit()\n    expected = j.size()\n    assert k.size() == expected\n",
        "def test_size():\n    k = Kit()\n    assert k.size() == Kit().size()\n",
        "def test_size():\n    expected = Kit().size()\n    assert Kit().size() == expected\n",
        // Through the module, and with a string argument.
        "import size\n\n\ndef test_size():\n    k = size.Kit()\n    expected = k.size()\n    assert size.Kit().size() == expected\n",
        "def test_size():\n    k = Kit(cap=int('0'))\n    expected = k.size()\n    assert k.size() == expected\n",
    ] {
        let class = class_of(test)?;
        if class != "weakly_exposed" {
            return Err(format!("both sides run the method: {class} for {test:?}"));
        }
    }
    Ok(())
}

/// An expected value that does not run the changed method keeps credit.
#[test]
fn an_independent_expected_value_keeps_credit() -> Result<(), String> {
    for test in [
        "def test_size():\n    k = Kit()\n    assert k.size() == 2\n",
        // Another class's method, and a local of another type.
        "def test_size():\n    k = Kit()\n    expected = Other().count()\n    assert k.size() == expected\n",
        "def test_size():\n    k = Kit()\n    o = Other()\n    expected = o.count()\n    assert k.size() == expected\n",
        // An attribute between the constructor and the method.
        "def test_size():\n    expected = Kit().log.count(1) + 2\n    assert Kit().size() == expected\n",
        // A receiver that a parameter, not the module constant, supplies.
        "class Fake:\n    def size(self):\n        return 2\n\n\nk = Kit()\n\n\n@pytest.mark.parametrize('k', [Fake()])\ndef test_size(k):\n    expected = k.size()\n    assert Kit().size() == expected\n",
        // An independent reference of the same method name.
        "import statistics as size_ref\n\n\ndef test_size():\n    assert Kit().size() == size_ref.size(2)\n",
        "class Ref:\n    def size(self):\n        return 2\n\n\nREF = Ref()\n\n\ndef test_size():\n    k = Kit()\n    assert k.size() == REF.size()\n",
        // A before-and-after comparison around a mutation of the receiver.
        "def test_size():\n    k = Kit()\n    before = k.size()\n    k.cap = 5\n    assert k.size() == before + 5\n",
        // The receiver name bound again by a loop, an import or a walrus.
        "def test_size():\n    k = Kit()\n    for k in [Other()]:\n        pass\n    expected = k.count()\n    assert Kit().size() == expected\n",
        // A receiver with a second binding that is no construction.
        "def test_size():\n    k = Kit()\n    k = Other()\n    expected = k.count()\n    assert Kit().size() == expected\n",
        // A receiver the test does not build from the class itself.
        "def test_size():\n    k = Kit()\n    box = {\"size\": lambda: 2}\n    expected = box[\"size\"]()\n    assert k.size() == expected\n",
        "def test_size():\n    k = Kit()\n    words = [\"a\", \"b\"]\n    expected = len(words)\n    assert k.size() == expected\n",
    ] {
        let class = class_of(test)?;
        if class != "exposed" {
            return Err(format!(
                "the expected value is independent: {class} for {test:?}"
            ));
        }
    }
    // A reference model: a class of the same name that the test file
    // defines, at module level or inside the test.
    for module in [
        "import size\n\n\nclass Kit:\n    def size(self):\n        return 2\n\n\ndef test_size():\n    expected = Kit().size()\n    assert size.Kit().size() == expected\n",
        "import size as m\n\n\ndef test_size():\n    class Kit:\n        def size(self):\n            return 2\n\n    ref = Kit()\n    expected = ref.size()\n    assert m.Kit().size() == expected\n",
    ] {
        let class = module_class(module)?;
        if class != "exposed" {
            return Err(format!(
                "the reference class is the test's own: {class} for {module:?}"
            ));
        }
    }
    Ok(())
}
