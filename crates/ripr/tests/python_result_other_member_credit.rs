//! #17865 part B: a changed store into one key or attribute of the object a
//! function returns is not noticed by an exact assertion on another one. Each
//! such edit reads `weakly_exposed`; an edit that can reach the asserted
//! member, or that can raise, keeps `exposed`. Every row was checked with real
//! pytest runs on the old and new source: the weak rows pass on both, the
//! exposed ones fail on the new source.

#![cfg(feature = "lang-python")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

impl Repo {
    /// `old` as `src/m.py` and `test` committed, then `new` committed on top.
    fn create(old: &str, new: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-python-result-other-member-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        if root.exists() {
            return Err(format!("scratch path already exists: {}", root.display()));
        }
        let repo = Self(root);
        repo.write(".gitignore", "__pycache__/\n")?;
        repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
        repo.write(
            "pyproject.toml",
            "[tool.pytest.ini_options]\npythonpath = [\"src\"]\n",
        )?;
        repo.write("src/m.py", old)?;
        repo.write("tests/test_m.py", test)?;
        let root = &repo.0;
        fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
        fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
        fixture_git_ok(root, &["config", "user.name", "fixture"])?;
        fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
        fixture_git_ok(root, &["add", "-A"])?;
        fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
        repo.write("src/m.py", new)?;
        fixture_git_ok(root, &["commit", "-q", "-am", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())
    }

    /// The one finding on `src/m.py:line`.
    fn finding(&self, line: u64) -> Result<serde_json::Value, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--base", "HEAD~1", "--format", "json"])
            .output()
            .map_err(|error| error.to_string())?;
        let report = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let value: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|error| format!("{error}: {report}"))?;
        let matching: Vec<&serde_json::Value> = value
            .get("findings")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter(|finding| {
                finding
                    .pointer("/probe/line")
                    .and_then(serde_json::Value::as_u64)
                    == Some(line)
            })
            .collect();
        match matching.as_slice() {
            [finding] => Ok((*finding).clone()),
            _ => Err(format!("expected one finding at line {line}: {report}")),
        }
    }
}

/// `(case, module, old text, new text, test)`: the edit replaces the one
/// `old text`, and the finding on that line must read `class`.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

fn read_as(rows: &[Row], class: &str) -> Result<Vec<serde_json::Value>, String> {
    let mut findings = Vec::new();
    for (case, module, from, to, test) in rows {
        if module.matches(from).count() != 1 {
            return Err(format!("{case}: the edit must name one place"));
        }
        let new = module.replacen(from, to, 1);
        let line = new
            .lines()
            .position(|text| text.contains(to))
            .and_then(|index| u64::try_from(index + 1).ok())
            .ok_or_else(|| format!("{case}: the edit must sit on one line"))?;
        let finding = Repo::create(module, &new, test)?
            .finding(line)
            .map_err(|error| format!("{case}: {error}"))?;
        let strong = finding
            .pointer("/related_tests/0/oracle_strength")
            .and_then(serde_json::Value::as_str);
        if strong != Some("strong") {
            return Err(format!(
                "{case}: the related test must be strong: {finding}"
            ));
        }
        if finding
            .get("classification")
            .and_then(serde_json::Value::as_str)
            != Some(class)
        {
            return Err(format!("{case}: expected {class}: {finding}"));
        }
        findings.push(finding);
    }
    Ok(findings)
}

const DICT: &str = "def h(s):\n    out = {\"a\": 1}\n    out[\"b\"] = \"x\"\n    return out\n";
const OTHER_KEY: &str = "from m import h\n\ndef test_p():\n    assert h(1)[\"a\"] == 1\n";
const TEXT_INPUT: &str = "from m import h\n\ndef test_p():\n    assert h(\"ab\")[\"a\"] == 1\n";
const OBJECT: &str = "class Out:\n    pass\n\ndef h(s):\n    out = Out()\n    out.a = 1\n    out.b = \"x\"\n    return out\n";

#[test]
fn an_assertion_on_another_member_is_not_credited() -> Result<(), String> {
    let findings = read_as(
        &[
            ("inline key", DICT, "= \"x\"", "= \"y\"", OTHER_KEY),
            (
                "result local",
                DICT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    r = h(1)\n    assert r[\"a\"] == 1\n",
            ),
            (
                "get",
                DICT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    assert h(1).get(\"a\") == 1\n",
            ),
            (
                "module call",
                DICT,
                "= \"x\"",
                "= \"y\"",
                "import m\n\ndef test_p():\n    assert m.h(1)[\"a\"] == 1\n",
            ),
            (
                "import alias",
                DICT,
                "= \"x\"",
                "= \"y\"",
                "from m import h as k\n\ndef test_p():\n    assert k(1)[\"a\"] == 1\n",
            ),
            (
                "method",
                "class V():\n    def build(self, s):\n        out = {\"a\": 1}\n        if s > 0:\n            out[\"b\"] = \"x\"\n        return out\n",
                "= \"x\"",
                "= \"y\"",
                "from m import V\n\ndef test_p():\n    assert V().build(1)[\"a\"] == 1\n",
            ),
            (
                "attribute",
                OBJECT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    assert h(1).a == 1\n",
            ),
            (
                "attribute of a result local",
                OBJECT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    r = h(1)\n    assert r.a == 1\n",
            ),
            (
                "number added to a parameter",
                "def h(s):\n    out = {\"a\": 1}\n    out[\"b\"] = s + 1\n    return out\n",
                "s + 1",
                "s + 2",
                OTHER_KEY,
            ),
            (
                "a number added, then multiplied",
                "def h(s):\n    out = {\"a\": 1}\n    out[\"b\"] = s + 1\n    return out\n",
                "s + 1",
                "s * 1",
                OTHER_KEY,
            ),
            (
                "another parameter",
                "def h(s, k=2):\n    out = {\"a\": 1}\n    out[\"b\"] = s\n    return out\n",
                "= s",
                "= k",
                OTHER_KEY,
            ),
            (
                "a name assigned before the changed line",
                "class V():\n    def build(self, s):\n        t = 5\n        out = {\"a\": 1}\n        out[\"b\"] = s\n        return out\n",
                "= s",
                "= t",
                "from m import V\n\ndef test_p():\n    assert V().build(1)[\"a\"] == 1\n",
            ),
            (
                "the asserted literal is the new value",
                "def h(s):\n    out = {\"a\": \"yes\"}\n    out[\"b\"] = \"no\"\n    return out\n",
                "= \"no\"",
                "= \"yes\"",
                "from m import h\n\ndef test_p():\n    assert h(1)[\"a\"] == \"yes\"\n",
            ),
        ],
        "weakly_exposed",
    )?;
    // The missing check names the member to assert on.
    for (finding, member) in findings.iter().zip(["[\"b\"]"; 6]) {
        let missing = finding
            .pointer("/missing/0")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if !missing.contains(&format!("Add an assertion on `{member}` of the result")) {
            return Err(format!("the missing check must name {member}: {finding}"));
        }
    }
    Ok(())
}

#[test]
fn an_assertion_that_reads_the_changed_member_keeps_exposed() -> Result<(), String> {
    read_as(
        &[
            (
                "the changed key",
                DICT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    assert h(1)[\"b\"] == \"x\"\n",
            ),
            (
                "the whole result",
                DICT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    assert h(1) == {\"a\": 1, \"b\": \"x\"}\n",
            ),
            (
                "both keys in one assertion",
                DICT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    assert h(1)[\"a\"] == 1 and h(1)[\"b\"] == \"x\"\n",
            ),
            (
                "a second assertion",
                DICT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    r = h(1)\n    assert r[\"a\"] == 1\n    assert r[\"b\"] == \"x\"\n",
            ),
            (
                "a computed key",
                DICT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    for k, v in {\"a\": 1, \"b\": \"x\"}.items():\n        assert h(1)[k] == v\n",
            ),
            (
                "the test copies the changed key",
                DICT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    r = h(1)\n    r[\"a\"] = r[\"b\"]\n    assert r[\"a\"] == \"x\"\n",
            ),
            (
                "the changed attribute",
                OBJECT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    assert h(1).b == \"x\"\n",
            ),
            (
                "every attribute through __dict__",
                OBJECT,
                "= \"x\"",
                "= \"y\"",
                "from m import h\n\ndef test_p():\n    assert h(1).__dict__ == {\"a\": 1, \"b\": \"x\"}\n",
            ),
        ],
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_store_that_can_reach_another_member_keeps_exposed() -> Result<(), String> {
    let copied = "from m import h\n\ndef test_p():\n    assert h(1)[\"a\"] == \"x\"\n";
    let attribute = "from m import h\n\ndef test_p():\n    assert h(1).c == \"x\"\n";
    read_as(
        &[
            (
                "a later key reads it",
                "def h(s):\n    out = {}\n    out[\"b\"] = \"x\"\n    out[\"a\"] = out[\"b\"]\n    return out\n",
                "= \"x\"",
                "= \"y\"",
                copied,
            ),
            (
                "an f-string reads it",
                "def h(s):\n    out = {}\n    out[\"b\"] = \"x\"\n    out[\"a\"] = f\"{out['b']}\"\n    return out\n",
                "= \"x\"",
                "= \"y\"",
                copied,
            ),
            (
                "a helper takes the object",
                "def fix(o):\n    o[\"a\"] = o[\"b\"]\n\ndef h(s):\n    out = {}\n    out[\"b\"] = \"x\"\n    fix(out)\n    return out\n",
                "= \"x\"",
                "= \"y\"",
                copied,
            ),
            (
                "an alias",
                "def h(s):\n    out = {}\n    out[\"b\"] = \"x\"\n    p = out\n    p[\"a\"] = p[\"b\"]\n    return out\n",
                "= \"x\"",
                "= \"y\"",
                copied,
            ),
            (
                "a property",
                "class Out:\n    @property\n    def c(self):\n        return self.b\n\ndef h(s):\n    out = Out()\n    out.b = \"x\"\n    return out\n",
                "= \"x\"",
                "= \"y\"",
                attribute,
            ),
            (
                "a property added after the class",
                "class Out:\n    pass\n\nOut.c = property(lambda self: self.b)\n\ndef h(s):\n    out = Out()\n    out.b = \"x\"\n    return out\n",
                "= \"x\"",
                "= \"y\"",
                attribute,
            ),
            (
                "a base class with a property",
                "class Base:\n    @property\n    def c(self):\n        return self.b\n\nclass Out(Base):\n    pass\n\ndef h(s):\n    out = Out()\n    out.b = \"x\"\n    return out\n",
                "= \"x\"",
                "= \"y\"",
                attribute,
            ),
            (
                "a recursive call reads it",
                "def h(s):\n    out = {\"a\": 1}\n    if s > 0:\n        out[\"a\"] = h(0)[\"b\"]\n    out[\"b\"] = \"x\"\n    return out\n",
                "= \"x\"",
                "= \"y\"",
                copied,
            ),
        ],
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_new_value_that_can_raise_or_run_code_keeps_exposed() -> Result<(), String> {
    read_as(
        &[
            ("attribute", DICT, "= \"x\"", "= s.nope", OTHER_KEY),
            ("index", DICT, "= \"x\"", "= [][0]", OTHER_KEY),
            ("unbound name", DICT, "= \"x\"", "= zzz", OTHER_KEY),
            (
                "division",
                "def h(s):\n    out = {\"a\": 1}\n    out[\"b\"] = s + 1\n    return out\n",
                "s + 1",
                "s / 0",
                OTHER_KEY,
            ),
            (
                "a string multiplied before the edit",
                "def h(s):\n    out = {\"a\": 1}\n    out[\"b\"] = s * 2\n    return out\n",
                "s * 2",
                "s + 2",
                TEXT_INPUT,
            ),
            (
                "a string multiplied from the left",
                "def h(s):\n    out = {\"a\": 1}\n    out[\"b\"] = 2 * s\n    return out\n",
                "2 * s",
                "2 + s",
                TEXT_INPUT,
            ),
            (
                "a string multiplied by a float",
                "def h(s):\n    out = {\"a\": 1}\n    out[\"b\"] = s * 2\n    return out\n",
                "s * 2",
                "s * 2.5",
                TEXT_INPUT,
            ),
            (
                "a name bound after the changed line",
                "def h(s):\n    out = {\"a\": 1}\n    out[\"b\"] = s\n    t = 5\n    return out\n",
                "= s",
                "= t",
                OTHER_KEY,
            ),
            (
                "an f-string name bound after the changed line",
                "def h(s):\n    out = {\"a\": 1}\n    out[\"b\"] = f\"{s}\"\n    t = 5\n    return out\n",
                "{s}",
                "{t}",
                OTHER_KEY,
            ),
            (
                "a name bound in a branch",
                "def h(s):\n    out = {\"a\": 1}\n    if s > 5:\n        t = 5\n    out[\"b\"] = s\n    return out\n",
                "= s",
                "= t",
                OTHER_KEY,
            ),
            (
                "a name only a comment holds",
                "def h(s):\n    out = {\"a\": 1}\n    # u\n    out[\"b\"] = s\n    return out\n",
                "= s",
                "= u",
                OTHER_KEY,
            ),
            (
                "a dropped call that changed another member",
                "def h(s):\n    xs = [1, 2]\n    out = {}\n    out[\"b\"] = xs.pop()\n    out[\"a\"] = xs\n    return out\n",
                "xs.pop()",
                "xs[-1]",
                "from m import h\n\ndef test_p():\n    assert h(1)[\"a\"] == [1]\n",
            ),
        ],
        "exposed",
    )
    .map(drop)
}
