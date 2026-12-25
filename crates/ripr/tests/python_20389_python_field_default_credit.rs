//! #20389: a changed class field default (`tag: str = "none"` -> `"nil"`,
//! `retries: int = 3` -> `4`) is not observed by an assertion that reads
//! another field of the object, or that reads the changed field of an object
//! the test built with that field passed by keyword. When every related
//! assertion has one of those two shapes the edit reads `weakly_exposed`;
//! any assertion that can read the default keeps `exposed`.
//!
//! Every case below was run against real pytest (Pydantic 2 and
//! pydantic-settings installed) on the old and the new source; the outcome
//! is stated on the case as `pytest: <old> -> <new>`.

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
    /// `old` as `models.py` and `test` committed, then `new` committed on top.
    fn create(old: &str, new: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-python-field-default-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        if root.exists() {
            return Err(format!("scratch path already exists: {}", root.display()));
        }
        let repo = Self(root);
        repo.write(".gitignore", "__pycache__/\n")?;
        repo.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
        repo.write("models.py", old)?;
        repo.write("test_models.py", test)?;
        let root = &repo.0;
        fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
        fixture_git_ok(root, &["config", "core.autocrlf", "false"])?;
        fixture_git_ok(root, &["config", "commit.gpgsign", "false"])?;
        fixture_git_ok(root, &["config", "user.name", "fixture"])?;
        fixture_git_ok(root, &["config", "user.email", "fixture@example.invalid"])?;
        fixture_git_ok(root, &["add", "-A"])?;
        fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
        repo.write("models.py", new)?;
        fixture_git_ok(root, &["commit", "-q", "-am", "change"])?;
        Ok(repo)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::create_dir_all(&self.0).map_err(|error| error.to_string())?;
        std::fs::write(self.0.join(name), text).map_err(|error| error.to_string())
    }

    /// The one finding of the change.
    fn finding(&self) -> Result<serde_json::Value, String> {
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
        let findings = value
            .get("findings")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        match findings.as_slice() {
            [finding] => Ok(finding.clone()),
            _ => Err(format!("expected one finding: {report}")),
        }
    }
}

/// One edit of `source` (`old_line` -> `new_line`) under one test file.
struct Case {
    label: &'static str,
    source: &'static str,
    old_line: &'static str,
    new_line: &'static str,
    test: &'static str,
}

fn classify(case: &Case) -> Result<serde_json::Value, String> {
    if case.source.matches(case.old_line).count() != 1 {
        return Err(format!("{}: the old line must occur once", case.label));
    }
    let new = case.source.replace(case.old_line, case.new_line);
    Repo::create(case.source, &new, case.test)?.finding()
}

fn all_read(cases: &[Case], classification: &str) -> Result<(), String> {
    for case in cases {
        let finding = classify(case)?;
        let class = finding
            .get("classification")
            .and_then(serde_json::Value::as_str);
        if class != Some(classification) {
            return Err(format!(
                "{}: expected {classification}: {finding}",
                case.label
            ));
        }
    }
    Ok(())
}

const MODEL: &str = "from pydantic import BaseModel\n\n\nclass Item(BaseModel):\n    name: str\n    tag: str = \"none\"\n    retries: int = 3\n";
const TAG_OLD: &str = "    tag: str = \"none\"";
const TAG_NEW: &str = "    tag: str = \"nil\"";
const RETRIES_OLD: &str = "    retries: int = 3";
const RETRIES_NEW: &str = "    retries: int = 4";
const PLAIN: &str = "class Item:\n    name = \"none\"\n    tag = \"none\"\n";
const PLAIN_OLD: &str = "    tag = \"none\"";
const PLAIN_NEW: &str = "    tag = \"nil\"";
const SETTINGS: &str = "from pydantic_settings import BaseSettings\n\n\nclass Settings(BaseSettings):\n    api_algorithm: str = \"HS256\"\n    debug: bool = False\n";
const ALGORITHM_OLD: &str = "    api_algorithm: str = \"HS256\"";
const ALGORITHM_NEW: &str = "    api_algorithm: str = \"HS512\"";

fn tag(label: &'static str, test: &'static str) -> Case {
    Case {
        label,
        source: MODEL,
        old_line: TAG_OLD,
        new_line: TAG_NEW,
        test,
    }
}

fn retries(label: &'static str, test: &'static str) -> Case {
    Case {
        label,
        source: MODEL,
        old_line: RETRIES_OLD,
        new_line: RETRIES_NEW,
        test,
    }
}

#[test]
fn a_read_of_another_field_does_not_observe_the_default() -> Result<(), String> {
    all_read(
        &[
            // pytest: 1 passed -> 1 passed
            tag(
                "the old text on another field",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"none\").name == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 passed
            retries(
                "an int default, another field read",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"a\").name == \"a\"\n",
            ),
            // pytest: 1 passed -> 1 passed
            tag(
                "through a local",
                "from models import Item\n\n\ndef test_it():\n    item = Item(name=\"none\")\n    assert item.name == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 passed
            tag(
                "the literal on the left",
                "from models import Item\n\n\ndef test_it():\n    assert \"none\" == Item(name=\"none\").name\n",
            ),
            // pytest: 1 passed -> 1 passed
            Case {
                label: "a plain class",
                source: PLAIN,
                old_line: PLAIN_OLD,
                new_line: PLAIN_NEW,
                test: "from models import Item\n\n\ndef test_it():\n    assert Item().name == \"none\"\n",
            },
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_read_of_a_value_the_test_passed_does_not_observe_the_default() -> Result<(), String> {
    all_read(
        &[
            // pytest: 1 passed -> 1 passed
            tag(
                "keyword, inline",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"ab\", tag=\"none\").tag == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 passed
            tag(
                "keyword, through a local",
                "from models import Item\n\n\ndef test_it():\n    item = Item(name=\"ab\", tag=\"none\")\n    assert item.tag == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 passed
            retries(
                "an int keyword",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"a\", retries=3).retries == 3\n",
            ),
            // pytest: 1 passed -> 1 passed
            tag(
                "both shapes in one test",
                "from models import Item\n\n\ndef test_it():\n    item = Item(name=\"none\", tag=\"none\")\n    assert item.name == \"none\"\n    assert item.tag == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 passed
            Case {
                label: "a settings class built with the keyword",
                source: SETTINGS,
                old_line: ALGORITHM_OLD,
                new_line: ALGORITHM_NEW,
                test: "from models import Settings\n\n\ndef test_it():\n    assert Settings(api_algorithm=\"HS256\").api_algorithm == \"HS256\"\n",
            },
        ],
        "weakly_exposed",
    )
}

const TAG_SETTINGS: &str = "from pydantic_settings import BaseSettings\n\n\nclass Item(BaseSettings):\n    name: str\n    tag: str = \"none\"\n    retries: int = 3\n    note: str | None = \"none\"\n";
const READS_NAME: &str =
    "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"x\").name == \"x\"\n";

fn settings(
    label: &'static str,
    old_line: &'static str,
    new_line: &'static str,
    test: &'static str,
) -> Case {
    Case {
        label,
        source: TAG_SETTINGS,
        old_line,
        new_line,
        test,
    }
}

#[test]
fn a_default_the_settings_class_rejects_keeps_exposed() -> Result<(), String> {
    const CONFIGURED: &str = "from pydantic import BaseModel\n\n\nclass Item(BaseModel):\n    model_config = {\"validate_default\": True}\n    name: str\n    tag: str = \"none\"\n";
    all_read(
        &[
            // pytest: 1 passed -> 1 failed (ValidationError)
            settings("None for a str", TAG_OLD, "    tag: str = None", READS_NAME),
            // pytest: 1 passed -> 1 failed (ValidationError)
            settings(
                "None for an int",
                RETRIES_OLD,
                "    retries: int = None",
                READS_NAME,
            ),
            // pytest: 1 passed -> 1 failed (ValidationError)
            settings(
                "text for an int",
                RETRIES_OLD,
                "    retries: int = \"3s\"",
                READS_NAME,
            ),
            // pytest: 1 passed -> 1 failed (ValidationError)
            Case {
                label: "a model that validates its defaults",
                source: CONFIGURED,
                old_line: TAG_OLD,
                new_line: "    tag: str = None",
                test: READS_NAME,
            },
        ],
        "exposed",
    )
}

#[test]
fn a_default_the_settings_class_accepts_is_not_observed() -> Result<(), String> {
    all_read(
        &[
            // pytest: 1 passed -> 1 passed
            settings("a str for a str", TAG_OLD, TAG_NEW, READS_NAME),
            // pytest: 1 passed -> 1 passed
            settings(
                "an int for an int",
                RETRIES_OLD,
                "    retries: int = -4",
                READS_NAME,
            ),
            // pytest: 1 passed -> 1 passed
            settings(
                "None for an optional",
                "    note: str | None = \"none\"",
                "    note: str | None = None",
                READS_NAME,
            ),
            // pytest: 1 passed -> 1 passed (an unused default is not checked)
            settings(
                "a rejected default the test never falls back to",
                TAG_OLD,
                "    tag: str = None",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"x\", tag=\"none\").tag == \"none\"\n",
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn the_finding_names_the_field_and_what_the_assertion_read() -> Result<(), String> {
    let finding = classify(&tag(
        "reason text",
        "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"none\").name == \"none\"\n",
    ))?;
    let text = finding.to_string();
    for part in [
        "every related assertion reads another field (`name`)",
        "without observing the changed default",
        "Build `Item` without passing `tag` and assert on the `tag` of that object.",
    ] {
        if !text.contains(part) {
            return Err(format!("the finding must say {part:?}: {finding}"));
        }
    }
    let supplied = classify(&tag(
        "reason text, supplied",
        "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"ab\", tag=\"none\").tag == \"none\"\n",
    ))?;
    if !supplied
        .to_string()
        .contains("reads `tag` on an object the test built with `tag=` passed")
    {
        return Err(format!(
            "the finding must name the passed keyword: {supplied}"
        ));
    }
    Ok(())
}

#[test]
fn an_assertion_that_reads_the_default_keeps_exposed() -> Result<(), String> {
    all_read(
        &[
            // pytest: 1 passed -> 1 failed
            tag(
                "the default, inline",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"ab\").tag == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 failed
            tag(
                "the default, through a local",
                "from models import Item\n\n\ndef test_it():\n    item = Item(name=\"ab\")\n    assert item.tag == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 failed
            retries(
                "an int default",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"a\").retries == 3\n",
            ),
            // pytest: 1 passed -> 1 failed
            retries(
                "the whole dump",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"a\").model_dump() == {\"name\": \"a\", \"tag\": \"none\", \"retries\": 3}\n",
            ),
            // pytest: 1 passed -> 1 failed
            tag(
                "one blind assertion beside one that reads the default",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"none\").name == \"none\"\n    assert Item(name=\"ab\").tag == \"none\"\n",
            ),
            // pytest: 2 passed -> 1 failed, 1 passed
            tag(
                "one blind test beside one that reads the default",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"none\").name == \"none\"\n\n\ndef test_default():\n    assert Item(name=\"ab\").tag == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 failed
            retries(
                "object equality",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"a\") == Item(name=\"a\", retries=3)\n",
            ),
            // pytest: 1 passed -> 1 failed
            tag(
                "a subscript of the dump",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"ab\").model_dump()[\"tag\"] == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 failed
            Case {
                label: "a plain class, the default read",
                source: PLAIN,
                old_line: PLAIN_OLD,
                new_line: PLAIN_NEW,
                test: "from models import Item\n\n\ndef test_it():\n    assert Item().tag == \"none\"\n",
            },
            // pytest: 1 passed -> 1 failed
            Case {
                label: "a settings class with the variable removed",
                source: SETTINGS,
                old_line: ALGORITHM_OLD,
                new_line: ALGORITHM_NEW,
                test: "from models import Settings\n\n\ndef test_it(monkeypatch):\n    monkeypatch.delenv(\"API_ALGORITHM\", raising=False)\n    assert Settings().api_algorithm == \"HS256\"\n",
            },
        ],
        "exposed",
    )
}

#[test]
fn a_construction_the_gate_cannot_read_keeps_exposed() -> Result<(), String> {
    all_read(
        &[
            // pytest: 1 passed -> 1 failed
            tag(
                "unpacked keywords from a local",
                "from models import Item\n\n\ndef test_it():\n    kw = {\"name\": \"ab\"}\n    assert Item(**kw).tag == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 failed
            tag(
                "unpacked literal keywords",
                "from models import Item\n\n\ndef test_it():\n    assert Item(**{\"name\": \"ab\"}).tag == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 failed
            tag(
                "an argument that reads the default",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=Item(name=\"q\").tag).name == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 failed
            tag(
                "the keyword passes the default back in",
                "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"a\", tag=Item(name=\"q\").tag).tag == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 failed
            tag(
                "a helper that receives the object",
                "from models import Item\n\n\ndef check(i):\n    assert i.tag == \"none\"\n\n\ndef test_it():\n    item = Item(name=\"none\")\n    check(item)\n    assert item.name == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 passed (the store supplies the value; the
            // gate does not read stores, so the earlier class stands)
            tag(
                "a store before the read",
                "from models import Item\n\n\ndef test_it():\n    item = Item(name=\"ab\")\n    item.tag = \"none\"\n    assert item.tag == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 passed (a second statement kind; the
            // earlier class stands)
            tag(
                "an expected error beside a blind assertion",
                "import pytest\nfrom models import Item\n\n\ndef test_it():\n    with pytest.raises(Exception):\n        Item()\n    assert Item(name=\"none\").name == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 passed (unittest forms are not read; the
            // earlier class stands)
            tag(
                "assertEqual on another field",
                "import unittest\nfrom models import Item\n\n\nclass T(unittest.TestCase):\n    def test_it(self):\n        self.assertEqual(Item(name=\"none\").name, \"none\")\n",
            ),
            // pytest: 1 passed -> 1 failed
            tag(
                "assertEqual on the default",
                "import unittest\nfrom models import Item\n\n\nclass T(unittest.TestCase):\n    def test_it(self):\n        self.assertEqual(Item(name=\"ab\").tag, \"none\")\n",
            ),
            // pytest: 1 passed -> 1 error (the requested fixture asserts on
            // the default)
            tag(
                "a fixture that asserts on the default",
                "import pytest\nfrom models import Item\n\n\n@pytest.fixture\ndef checked():\n    assert Item(name=\"a\").tag == \"none\"\n\n\ndef test_it(checked):\n    assert Item(name=\"none\").name == \"none\"\n",
            ),
            // pytest: 1 passed -> 1 passed (the environment supplies the
            // value; not modelled, the earlier class stands)
            Case {
                label: "a settings value from the environment",
                source: SETTINGS,
                old_line: ALGORITHM_OLD,
                new_line: ALGORITHM_NEW,
                test: "from models import Settings\n\n\ndef test_it(monkeypatch):\n    monkeypatch.setenv(\"API_ALGORITHM\", \"HS256\")\n    settings = Settings()\n    assert settings.api_algorithm == \"HS256\"\n",
            },
        ],
        "exposed",
    )
}

#[test]
fn a_class_that_can_carry_the_default_elsewhere_keeps_exposed() -> Result<(), String> {
    all_read(
        &[
            // pytest: 1 passed -> 1 failed
            Case {
                label: "a validator copies the default into the other field",
                source: "from pydantic import BaseModel, model_validator\n\n\nclass Item(BaseModel):\n    name: str = \"\"\n    tag: str = \"none\"\n\n    @model_validator(mode=\"after\")\n    def fill(self):\n        if not self.name:\n            self.name = self.tag\n        return self\n",
                old_line: TAG_OLD,
                new_line: TAG_NEW,
                test: "from models import Item\n\n\ndef test_it():\n    assert Item().name == \"none\"\n",
            },
            // pytest: 1 passed -> 1 failed
            Case {
                label: "an __init__ copies the default into the other field",
                source: "class Item:\n    name = \"x\"\n    tag = \"none\"\n\n    def __init__(self, name=None, tag=None):\n        self.name = name or self.tag\n",
                old_line: PLAIN_OLD,
                new_line: PLAIN_NEW,
                test: "from models import Item\n\n\ndef test_it():\n    assert Item().name == \"none\"\n",
            },
            // pytest: 1 passed -> 1 passed (a method names both fields, so
            // the file is not read in full; the earlier class stands)
            Case {
                label: "a method names the other field",
                source: "from pydantic import BaseModel\n\n\nclass Item(BaseModel):\n    name: str\n    tag: str = \"none\"\n\n    def label(self):\n        return self.name + self.tag\n",
                old_line: TAG_OLD,
                new_line: TAG_NEW,
                test: "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"none\").name == \"none\"\n",
            },
            // pytest: 1 passed -> 1 failed
            Case {
                label: "a property reads the default",
                source: "from pydantic import BaseModel\n\n\nclass Item(BaseModel):\n    name: str\n    tag: str = \"none\"\n\n    @property\n    def shown(self):\n        return self.tag\n",
                old_line: TAG_OLD,
                new_line: TAG_NEW,
                test: "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"a\").shown == \"none\"\n",
            },
            // pytest: 1 passed -> 1 failed (a class variable ignores the keyword)
            Case {
                label: "a ClassVar ignores the keyword",
                source: "from typing import ClassVar\nfrom pydantic import BaseModel\n\n\nclass Item(BaseModel):\n    name: str\n    tag: ClassVar[str] = \"none\"\n",
                old_line: "    tag: ClassVar[str] = \"none\"",
                new_line: "    tag: ClassVar[str] = \"nil\"",
                test: "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"a\", tag=\"none\").tag == \"none\"\n",
            },
            // pytest: 1 passed -> 1 failed (a private attribute ignores the keyword)
            Case {
                label: "a private attribute ignores the keyword",
                source: "from pydantic import BaseModel\n\n\nclass Item(BaseModel):\n    name: str\n    _tag: str = \"none\"\n",
                old_line: "    _tag: str = \"none\"",
                new_line: "    _tag: str = \"nil\"",
                test: "from models import Item\n\n\ndef test_it():\n    assert Item(name=\"a\", _tag=\"none\")._tag == \"none\"\n",
            },
            // pytest: 1 passed -> 1 failed (the alias generator renames the keyword)
            Case {
                label: "a model config renames the keyword",
                source: "from pydantic import BaseModel, ConfigDict\n\n\nclass Item(BaseModel):\n    model_config = ConfigDict(alias_generator=str.upper)\n    name: str = \"n\"\n    tag: str = \"none\"\n",
                old_line: TAG_OLD,
                new_line: TAG_NEW,
                test: "from models import Item\n\n\ndef test_it():\n    assert Item(tag=\"none\").tag == \"none\"\n",
            },
            // pytest: 1 passed -> 1 passed (the file binds the class name a
            // second time, so the class is not read; the earlier class stands)
            Case {
                label: "the class name is rebound after the class",
                source: "def wrap(cls):\n    class W(cls):\n        @property\n        def label(self):\n            return \"none\"\n    return W\n\n\nclass Item:\n    name = \"none\"\n    tag = \"none\"\n\n\nItem = wrap(Item)\n",
                old_line: PLAIN_OLD,
                new_line: PLAIN_NEW,
                test: "from models import Item\n\n\ndef test_it():\n    assert Item().name == \"none\"\n",
            },
            // pytest: 2 passed -> 1 failed, 1 passed
            Case {
                label: "another test reads the default on the class",
                source: PLAIN,
                old_line: PLAIN_OLD,
                new_line: PLAIN_NEW,
                test: "from models import Item\n\n\ndef test_it():\n    assert Item().name == \"none\"\n\n\ndef test_cls():\n    assert Item.tag == \"none\"\n",
            },
        ],
        "exposed",
    )
}
