//! #17962: an edit that changes only what a function writes (a `print`, a
//! stream write, a file write, a call on a passed-in collaborator) cannot
//! change what it returns, so an exact assertion on the call's result does
//! not notice it. Nor does a store into a parameter's item or attribute, a
//! module object or an unused local. Each such edit reads `weakly_exposed`, while a test that
//! may read the written channel (a capture, a collaborator or path it reads
//! after the call), or an owner that returns what it wrote, keeps `exposed`. Every case below was checked against real pytest runs on the
//! old and new source: the weak cases pass on both, the exposed ones fail on
//! the new source.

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
            "ripr-python-effect-only-{}-{}",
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

fn str_at<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(serde_json::Value::as_str)
}

/// The fixture reads as intended: the one related test is strong (its exact
/// assertion is in place), so a class change comes from the credit gate.
fn reads_as(
    old: &str,
    new: &str,
    test: &str,
    line: u64,
    classification: &str,
) -> Result<serde_json::Value, String> {
    let repo = Repo::create(old, new, test)?;
    let finding = repo.finding(line)?;
    let strong = finding
        .get("related_tests")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|rows| {
            rows.len() == 1
                && rows[0]
                    .get("oracle_strength")
                    .and_then(serde_json::Value::as_str)
                    == Some("strong")
        });
    if !strong {
        return Err(format!("precondition, one strong related test: {finding}"));
    }
    if str_at(&finding, "classification") != Some(classification) {
        return Err(format!("expected {classification}: {finding}"));
    }
    Ok(finding)
}

const PRINT_OLD: &str = "def run(n):\n    print(\"ran\", n)\n    return n\n";
const PRINT_NEW: &str = "def run(n):\n    print(\"done\", n)\n    return n\n";
const RESULT_TEST: &str = "from m import run\n\n\ndef test_p():\n    assert run(2) == 2\n";

#[test]
fn a_changed_print_is_not_credited_through_the_return_value() -> Result<(), String> {
    let finding = reads_as(PRINT_OLD, PRINT_NEW, RESULT_TEST, 2, "weakly_exposed")?;
    // The card asks for the output the edit changes, not another result pin.
    let missing = finding
        .pointer("/python_repair_card/missing_discriminator")
        .and_then(serde_json::Value::as_str);
    if missing != Some("output contains \"done\"") {
        return Err(format!("the card names the changed output: {finding}"));
    }
    Ok(())
}

#[test]
fn a_test_that_reads_captured_output_keeps_exposed() -> Result<(), String> {
    reads_as(
        PRINT_OLD,
        PRINT_NEW,
        "from m import run\n\n\ndef test_p(capsys):\n    assert run(2) == 2\n    assert capsys.readouterr().out == \"ran 2\\n\"\n",
        2,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_print_under_redirect_returned_by_the_owner_keeps_exposed() -> Result<(), String> {
    let old = "import contextlib\nimport io\n\n\ndef run(n):\n    buf = io.StringIO()\n    with contextlib.redirect_stdout(buf):\n        print(\"ran\", n)\n    return buf.getvalue()\n";
    reads_as(
        old,
        &old.replace("\"ran\"", "\"done\""),
        "from m import run\n\n\ndef test_p():\n    assert run(2) == \"ran 2\\n\"\n",
        8,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_print_whose_argument_runs_code_keeps_exposed() -> Result<(), String> {
    // `d.pop(...)` changes the returned dict, so the edit is not effect-only.
    let old = "def run(d):\n    print(\"ran\", d.pop(\"a\"))\n    return d\n";
    reads_as(
        old,
        &old.replace("\"a\"", "\"b\""),
        "from m import run\n\n\ndef test_p():\n    assert run({\"a\": 1, \"b\": 2}) == {\"b\": 2}\n",
        2,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_changed_stderr_write_is_not_credited_through_the_return_value() -> Result<(), String> {
    let old = "import sys\n\n\ndef run(n):\n    sys.stderr.write(\"ran\\n\")\n    return n\n";
    reads_as(
        old,
        &old.replace("\"ran", "\"done"),
        RESULT_TEST,
        5,
        "weakly_exposed",
    )
    .map(drop)
}

#[test]
fn a_changed_file_write_is_not_credited_through_the_return_value() -> Result<(), String> {
    let old = "def run(path, n):\n    path.write_text(\"v1 %d\" % n)\n    return n\n";
    reads_as(
        old,
        &old.replace("v1", "v2"),
        "from m import run\n\n\ndef test_p(tmp_path):\n    assert run(tmp_path / \"o.txt\", 2) == 2\n",
        2,
        "weakly_exposed",
    )
    .map(drop)
}

#[test]
fn a_file_the_owner_reads_back_keeps_exposed() -> Result<(), String> {
    let old =
        "def run(path, n):\n    path.write_text(\"v1 %d\" % n)\n    return path.read_text()\n";
    reads_as(
        old,
        &old.replace("v1", "v2"),
        "from m import run\n\n\ndef test_p(tmp_path):\n    assert run(tmp_path / \"o.txt\", 2) == \"v1 2\"\n",
        2,
        "exposed",
    )
    .map(drop)
}

const SINK_OLD: &str = "def run(sink, n):\n    sink.send(\"ran\", n)\n    return n\n";

#[test]
fn a_changed_collaborator_call_is_not_credited_through_the_return_value() -> Result<(), String> {
    reads_as(
        SINK_OLD,
        &SINK_OLD.replace("\"ran\"", "\"done\""),
        "from unittest.mock import Mock\n\nfrom m import run\n\n\ndef test_p():\n    assert run(Mock(), 2) == 2\n",
        2,
        "weakly_exposed",
    )
    .map(drop)
}

#[test]
fn a_mock_that_pins_the_collaborator_call_keeps_exposed() -> Result<(), String> {
    reads_as(
        SINK_OLD,
        &SINK_OLD.replace("\"ran\"", "\"done\""),
        "from unittest.mock import Mock\n\nfrom m import run\n\n\ndef test_p():\n    s = Mock()\n    assert run(s, 2) == 2\n    s.send.assert_called_once_with(\"ran\", 2)\n",
        2,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_collaborator_the_owner_reads_back_keeps_exposed() -> Result<(), String> {
    let old = "def run(sink, n):\n    sink.send(\"ran\", n)\n    return sink.sent\n";
    reads_as(
        old,
        &old.replace("\"ran\"", "\"done\""),
        "from m import run\n\n\nclass Sink:\n    def send(self, *args):\n        self.sent = args\n\n\ndef test_p():\n    assert run(Sink(), 2) == (\"ran\", 2)\n",
        2,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_method_print_is_not_credited_through_the_return_value() -> Result<(), String> {
    let old =
        "class Doubler:\n    def run(self, n):\n        print(\"ran\", n)\n        return n * 2\n";
    reads_as(
        old,
        &old.replace("\"ran\"", "\"done\""),
        "from m import Doubler\n\n\ndef test_p():\n    doubler = Doubler()\n    assert doubler.run(2) == 4\n",
        3,
        "weakly_exposed",
    )
    .map(drop)
}

#[test]
fn a_print_that_replaces_a_rebinding_keeps_exposed() -> Result<(), String> {
    // The old line changed the returned value; the edit removes that.
    reads_as(
        "def run(n):\n    n = n + 1\n    return n\n",
        "def run(n):\n    print(n + 1)\n    return n\n",
        "from m import run\n\n\ndef test_p():\n    assert run(2) == 3\n",
        2,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_destructured_capfd_read_keeps_exposed() -> Result<(), String> {
    reads_as(
        PRINT_OLD,
        PRINT_NEW,
        "from m import run\n\n\ndef test_p(capfd):\n    assert run(2) == 2\n    out, err = capfd.readouterr()\n    assert out == \"ran 2\\n\"\n",
        2,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_real_collaborator_read_after_the_call_keeps_exposed() -> Result<(), String> {
    reads_as(
        SINK_OLD,
        &SINK_OLD.replace("\"ran\"", "\"done\""),
        "from m import run\n\n\nclass Recorder:\n    def __init__(self):\n        self.log = []\n\n    def send(self, *args):\n        self.log.append(args)\n\n\ndef test_p():\n    sink = Recorder()\n    assert run(sink, 2) == 2\n    assert sink.log == [(\"ran\", 2)]\n",
        2,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_collaborator_local_never_read_again_is_not_credited() -> Result<(), String> {
    reads_as(
        SINK_OLD,
        &SINK_OLD.replace("\"ran\"", "\"done\""),
        "from unittest.mock import Mock\n\nfrom m import run\n\n\ndef test_p():\n    sink = Mock()\n    assert run(sink, 2) == 2\n",
        2,
        "weakly_exposed",
    )
    .map(drop)
}

#[test]
fn a_written_file_read_after_the_call_keeps_exposed() -> Result<(), String> {
    let old = "def run(path, n):\n    path.write_text(\"v1 %d\" % n)\n    return n\n";
    reads_as(
        old,
        &old.replace("v1", "v2"),
        "from m import run\n\n\ndef test_p(tmp_path):\n    assert run(tmp_path / \"o.txt\", 2) == 2\n    assert (tmp_path / \"o.txt\").read_text() == \"v1 2\"\n",
        2,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_helper_that_reads_module_state_keeps_exposed() -> Result<(), String> {
    // The test passes the module list itself, and `total()` reads it back.
    let old = "LOG = []\n\n\ndef total():\n    return sum(LOG)\n\n\ndef record(sink, n):\n    sink.append(n)\n    return total()\n";
    reads_as(
        old,
        &old.replace("sink.append(n)", "sink.append(n + 1)"),
        "from m import LOG, record\n\n\ndef test_p():\n    LOG.clear()\n    assert record(LOG, 2) == 2\n",
        9,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_caller_that_captures_the_output_keeps_exposed() -> Result<(), String> {
    let old = "import contextlib\nimport io\n\n\ndef emit(n):\n    print(\"v1\", n)\n    return 0\n\n\ndef run(n):\n    buf = io.StringIO()\n    with contextlib.redirect_stdout(buf):\n        emit(n)\n    return buf.getvalue()\n";
    let repo = Repo::create(
        old,
        &old.replace("\"v1\"", "\"v2\""),
        "from m import emit, run\n\n\ndef test_run():\n    assert run(2) == \"v1 2\\n\"\n\n\ndef test_emit():\n    assert emit(2) == 0\n",
    )?;
    let finding = repo.finding(6)?;
    if str_at(&finding, "classification") != Some("exposed") {
        return Err(format!("expected exposed: {finding}"));
    }
    Ok(())
}

const COUNTER_OLD: &str = "class Counter:\n    def __init__(self):\n        self.total = 0\n        self.count = 0\n\n    def add(self, x):\n        self.total += x\n        self.count += 1\n        return self.count\n";

#[test]
fn a_self_field_the_result_never_reads_is_not_credited() -> Result<(), String> {
    reads_as(
        COUNTER_OLD,
        &COUNTER_OLD.replace("self.total += x", "self.total += 2 * x"),
        "from m import Counter\n\n\ndef test_p():\n    counter = Counter()\n    assert counter.add(3) == 1\n",
        7,
        "weakly_exposed",
    )
    .map(drop)
}

#[test]
fn a_self_field_read_after_the_call_keeps_exposed() -> Result<(), String> {
    reads_as(
        COUNTER_OLD,
        &COUNTER_OLD.replace("self.total += x", "self.total += 2 * x"),
        "from m import Counter\n\n\ndef test_p():\n    counter = Counter()\n    assert counter.add(3) == 1\n    assert counter.total == 3\n",
        7,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_self_field_read_through_a_property_keeps_exposed() -> Result<(), String> {
    let old = "class Counter:\n    def __init__(self):\n        self.total = 0\n\n    @property\n    def average(self):\n        return self.total\n\n    def add(self, x):\n        self.total += x\n        return self.average\n";
    reads_as(
        old,
        &old.replace("self.total += x", "self.total += 2 * x"),
        "from m import Counter\n\n\ndef test_p():\n    counter = Counter()\n    assert counter.add(3) == 3\n",
        10,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_self_field_read_through_a_method_call_keeps_exposed() -> Result<(), String> {
    // #19409's unreturned-store guard credits a returned class member whose
    // own body reads the stored field, a called method as well as a property.
    let old = "class Counter:\n    def __init__(self):\n        self.total = 0\n\n    def doubled(self):\n        return self.total * 2\n\n    def add(self, x):\n        self.total += x\n        return self.doubled()\n";
    reads_as(
        old,
        &old.replace("self.total += x", "self.total += 2 * x"),
        "from m import Counter\n\n\ndef test_p():\n    counter = Counter()\n    assert counter.add(3) == 6\n",
        9,
        "exposed",
    )
    .map(drop)
}

#[test]
fn a_returned_property_that_never_reads_the_stored_field_stays_weak() -> Result<(), String> {
    // The member must read the stored field: `size` returns another field,
    // and a same-named property of another class in the file does not count.
    let old = "class Other:\n    @property\n    def size(self):\n        return self.total\n\n\nclass Counter:\n    def __init__(self):\n        self.total = 0\n        self.count = 0\n\n    @property\n    def size(self):\n        return self.count\n\n    def add(self, x):\n        self.total += x\n        return self.size\n";
    reads_as(
        old,
        &old.replace("self.total += x", "self.total += 2 * x"),
        "from m import Counter\n\n\ndef test_p():\n    counter = Counter()\n    assert counter.add(3) == 0\n",
        17,
        "weakly_exposed",
    )
    .map(drop)
}

#[test]
fn a_member_that_reads_the_stored_field_outside_its_result_stays_weak() -> Result<(), String> {
    // A property that only logs the field returns a constant, a bare method
    // reference is a bound method rather than the value, and a static method's
    // `self` is a plain parameter: none of them carries the store.
    let logs = "class Counter:\n    def __init__(self):\n        self.total = 0\n\n    @property\n    def label(self):\n        print(self.total)\n        return 0\n\n    def add(self, x):\n        self.total += x\n        return self.label\n";
    let bare = "class Counter:\n    def __init__(self):\n        self.total = 0\n\n    def average(self):\n        return self.total\n\n    def add(self, x):\n        self.total += x\n        return self.average\n";
    // `self.average.__name__.upper()` calls an attribute of the bound
    // method, never `average` itself.
    let chained = "class Counter:\n    def __init__(self):\n        self.total = 0\n\n    def average(self):\n        return self.total\n\n    def add(self, x):\n        self.total += x\n        return self.average.__name__.upper()\n";
    let static_member = "class Counter:\n    def __init__(self):\n        self.total = 0\n\n    @staticmethod\n    def average(self):\n        return self.total\n\n    def add(self, x):\n        self.total += x\n        return self.average(None)\n";
    for (old, line) in [(logs, 11), (bare, 9), (chained, 9), (static_member, 10)] {
        reads_as(
            old,
            &old.replace("self.total += x", "self.total += 2 * x"),
            "from m import Counter\n\n\ndef test_p():\n    counter = Counter()\n    assert counter.add(3) == 0\n",
            line,
            "weakly_exposed",
        )?;
    }
    Ok(())
}

#[test]
fn a_builder_that_returns_self_keeps_exposed() -> Result<(), String> {
    let old =
        "class Builder:\n    def set(self, n):\n        self.value = n * 3\n        return self\n";
    reads_as(
        old,
        &old.replace("n * 3", "n * 4"),
        "from m import Builder\n\n\ndef test_p():\n    builder = Builder()\n    assert builder.set(2).value == 6\n",
        3,
        "exposed",
    )
    .map(drop)
}

/// Each `(case, module, old text, new text, test)` row, whose changed line is
/// the one holding `new text`, reads `classification`.
fn rows_read_as(
    rows: &[(&str, &str, &str, &str, &str)],
    classification: &str,
) -> Result<(), String> {
    for (case, old, from, to, test) in rows {
        if old.matches(from).count() != 1 {
            return Err(format!("{case}: the edit must name one place"));
        }
        let new = old.replacen(from, to, 1);
        let line = new
            .lines()
            .position(|text| text.contains(to))
            .and_then(|index| u64::try_from(index + 1).ok())
            .ok_or_else(|| format!("{case}: the edit must be on one line"))?;
        reads_as(old, &new, test, line, classification)
            .map_err(|error| format!("{case}: {error}"))?;
    }
    Ok(())
}

const PUT: &str = "def put(d, n):\n    d[\"a\"] = n\n    return n\n";
const PUT_TEST: &str = "from m import put\n\n\ndef test_p():\n    assert put({}, 3) == 3\n";

#[test]
fn a_changed_store_into_a_parameter_is_not_credited_through_the_result() -> Result<(), String> {
    let attribute = "def put(d, n):\n    d.a = n\n    return n\n";
    rows_read_as(
        &[
            ("item", PUT, "] = n", "] = n + 1", PUT_TEST),
            ("another key", PUT, "[\"a\"]", "[\"b\"]", PUT_TEST),
            (
                "constant result",
                "def put(d, n):\n    d[\"a\"] = n\n    return True\n",
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef test_p():\n    assert put({}, 3) is True\n",
            ),
            (
                "length of the container",
                "def put(d, n):\n    d[\"a\"] = n\n    return len(d)\n",
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef test_p():\n    assert put({}, 3) == 1\n",
            ),
            (
                "augmented",
                "def put(d, n):\n    d[\"a\"] += n\n    return n\n",
                "+= n",
                "+= n + 1",
                "from m import put\n\n\ndef test_p():\n    assert put({\"a\": 0}, 3) == 3\n",
            ),
            (
                "slice",
                "def put(d, n):\n    d[0:1] = [n]\n    return n\n",
                "[n]",
                "[n + 1]",
                "from m import put\n\n\ndef test_p():\n    assert put([0], 3) == 3\n",
            ),
            (
                "nested item",
                "def put(d, n):\n    d[\"a\"][\"b\"] = n\n    return n\n",
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef test_p():\n    assert put({\"a\": {}}, 3) == 3\n",
            ),
            (
                "attribute",
                attribute,
                "= n",
                "= n + 1",
                "from m import put\n\n\nclass Obj:\n    pass\n\n\ndef test_p():\n    assert put(Obj(), 3) == 3\n",
            ),
            (
                "a local the test never reads again",
                PUT,
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef test_p():\n    d = {}\n    assert put(d, 3) == 3\n",
            ),
            (
                "the test reads another key",
                PUT,
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef test_p():\n    d = {\"b\": 1}\n    assert put(d, 3) == 3\n    assert d[\"b\"] == 1\n",
            ),
            (
                "the old item is returned",
                "def put(d, n):\n    seen = d.get(\"a\", 0)\n    d[\"a\"] = seen + 1\n    return seen\n",
                "seen + 1",
                "seen + 2",
                "from m import put\n\n\ndef test_p():\n    assert put({}, 3) == 0\n",
            ),
            (
                "method",
                "class Store:\n    def put(self, d, n):\n        d[\"a\"] = n\n        return n\n",
                "] = n",
                "] = n + 1",
                "from m import Store\n\n\ndef test_p():\n    store = Store()\n    assert store.put({}, 3) == 3\n",
            ),
            (
                "augmented through a local of the test",
                "def put(d, n):\n    d[\"a\"] += n\n    return n\n",
                "+= n",
                "+= n + 1",
                "from m import put\n\n\ndef test_p():\n    d = {\"a\": 0}\n    assert put(d, 3) == 3\n",
            ),
            (
                "a plain test class under a star import",
                "def put(d, n):\n    d.a = n\n    return n\n",
                "= n",
                "= n + 1",
                "from m import *\nfrom m import put\n\n\nclass Obj:\n    pass\n\n\ndef test_p():\n    assert put(Obj(), 3) == 3\n",
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_changed_store_the_test_can_still_see_keeps_exposed() -> Result<(), String> {
    rows_read_as(
        &[
            (
                "the test reads the item",
                PUT,
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef test_p():\n    d = {}\n    assert put(d, 3) == 3\n    assert d[\"a\"] == 3\n",
            ),
            (
                "the test reads it under another name",
                PUT,
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef test_p():\n    d = {}\n    view = d\n    assert put(d, 3) == 3\n    assert view[\"a\"] == 3\n",
            ),
            (
                "the owner returns the container",
                "def put(d, n):\n    d[\"a\"] = n\n    return d\n",
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef test_p():\n    assert put({}, 3) == {\"a\": 3}\n",
            ),
            (
                "a second call returns the stored value",
                "def put(d, n):\n    seen = d.get(\"a\", 0)\n    d[\"a\"] = seen + 1\n    return seen\n",
                "seen + 1",
                "seen + 2",
                "from m import put\n\n\ndef test_p():\n    d = {}\n    assert put(d, 3) == 0\n    assert put(d, 3) == 1\n",
            ),
            (
                "one object under two parameters",
                "def put(d, n, e):\n    d[\"a\"] = n\n    return e[\"a\"]\n",
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef test_p():\n    d = {}\n    assert put(d, 3, d) == 3\n",
            ),
            (
                "only the new value raises",
                PUT,
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef test_p():\n    assert put({}, \"x\") == \"x\"\n",
            ),
            (
                "a setter rejects the new value",
                "def put(d, n):\n    d.a = n\n    return n\n",
                "= n",
                "= n + 1",
                "from m import put\n\n\nclass Obj:\n    @property\n    def a(self):\n        return 1\n\n    @a.setter\n    def a(self, value):\n        if value > 3:\n            raise ValueError(value)\n\n\ndef test_p():\n    assert put(Obj(), 3) == 3\n",
            ),
            (
                "an in-place addition through a local alias",
                "def put(d, n):\n    x = d\n    x += n\n    return d\n",
                "+= n",
                "+= n + 1",
                "from m import put\n\n\nclass Tally:\n    def __init__(self):\n        self.seen = []\n\n    def __iadd__(self, other):\n        self.seen.append(other)\n        return self\n\n\ndef test_p():\n    tally = Tally()\n    assert put(tally, 3).seen == [3]\n",
            ),
            (
                "an in-place addition to the parameter",
                "def put(d, n):\n    d += n\n    return n\n",
                "+= n",
                "+= n + 1",
                "from m import put\n\n\nclass Tally:\n    def __init__(self):\n        self.seen = []\n\n    def __iadd__(self, other):\n        self.seen.append(other)\n        return self\n\n\ndef test_p():\n    tally = Tally()\n    assert put(tally, 3) == 3\n    assert tally.seen == [3]\n",
            ),
            (
                "an in-place addition to a held object",
                "def put(d, n):\n    d[\"a\"] += n\n    return n\n",
                "+= n",
                "+= n + 1",
                "from m import put\n\n\nclass Tally:\n    def __init__(self):\n        self.seen = []\n\n    def __iadd__(self, other):\n        self.seen.append(other)\n        return self\n\n\ndef test_p():\n    tally = Tally()\n    assert put({\"a\": tally}, 3) == 3\n    assert tally.seen == [3]\n",
            ),
            (
                "an in-place addition to a list item",
                "def put(d, n):\n    d[0] += n\n    return n\n",
                "+= n",
                "+= n + 1",
                "from m import put\n\n\nclass Tally:\n    def __init__(self):\n        self.seen = []\n\n    def __iadd__(self, other):\n        self.seen.append(other)\n        return self\n\n\ndef test_p():\n    tally = Tally()\n    assert put([tally], 3) == 3\n    assert tally.seen == [3]\n",
            ),
            (
                "a same-file helper reads the item",
                PUT,
                "] = n",
                "] = n + 1",
                "from m import put\n\n\ndef check(n):\n    d = {}\n    assert put(d, n) == n\n    assert d[\"a\"] == n\n\n\ndef test_p():\n    check(3)\n    assert put({}, 3) == 3\n",
            ),
            (
                "an inherited setter under a star import",
                "def put(d, n):\n    d.a = n\n    return n\n",
                "= n",
                "= n + 1",
                "from m import *\nfrom m import put\n\n\nclass Base:\n    @property\n    def a(self):\n        return 1\n\n    @a.setter\n    def a(self, value):\n        if value > 3:\n            raise ValueError(value)\n\n\nclass Obj(Base):\n    pass\n\n\ndef test_p():\n    assert put(Obj(), 3) == 3\n",
            ),
            (
                "a builtin that rejects the new value",
                "def put(d, n):\n    d[0] = n\n    return n\n",
                "= n",
                "= n + 1",
                "from m import *\nfrom m import put\n\n\ndef test_p():\n    assert put(bytearray(3), 255) == 255\n",
            ),
        ],
        "exposed",
    )
}

const LOGGED: &str = "LOG = {}\n\n\ndef put(n):\n    LOG[\"a\"] = n\n    return n\n";

#[test]
fn a_changed_module_store_or_unused_local_is_not_credited_through_the_result() -> Result<(), String>
{
    let test = "from m import put\n\n\ndef test_p():\n    assert put(3) == 3\n";
    rows_read_as(
        &[
            ("module dict", LOGGED, "] = n", "] = n + 1", test),
            (
                "global name",
                "LAST = None\n\n\ndef put(n):\n    global LAST\n    LAST = n * 3\n    return n\n",
                "n * 3",
                "n * 4",
                test,
            ),
            (
                "unused local",
                "def put(n):\n    debug = n\n    return n\n",
                "debug = n",
                "debug = n + 1",
                test,
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_changed_module_store_or_local_that_is_read_keeps_exposed() -> Result<(), String> {
    rows_read_as(
        &[
            (
                "the test reads the module dict",
                LOGGED,
                "] = n",
                "] = n + 1",
                "import m\nfrom m import put\n\n\ndef test_p():\n    assert put(3) == 3\n    assert m.LOG[\"a\"] == 3\n",
            ),
            (
                "a fixture reads the module dict",
                LOGGED,
                "] = n",
                "] = n + 1",
                "import pytest\n\nimport m\nfrom m import put\n\n\n@pytest.fixture(autouse=True)\ndef logged():\n    yield\n    assert m.LOG[\"a\"] == 3\n\n\ndef test_p():\n    assert put(3) == 3\n",
            ),
            (
                "a helper reads the module dict",
                "LOG = {}\n\n\ndef last():\n    return LOG[\"a\"]\n\n\ndef put(n):\n    LOG[\"a\"] = n\n    return n\n",
                "] = n",
                "] = n + 1",
                "from m import last, put\n\n\ndef test_p():\n    assert put(3) == 3\n    assert last() == 3\n",
            ),
            (
                "the local is returned",
                "def put(n):\n    debug = n\n    return debug\n",
                "debug = n",
                "debug = n + 1",
                "from m import put\n\n\ndef test_p():\n    assert put(3) == 3\n",
            ),
        ],
        "exposed",
    )
}

#[test]
fn the_missing_check_names_the_stored_slot() -> Result<(), String> {
    let finding = reads_as(
        PUT,
        &PUT.replace("] = n", "] = n + 1"),
        PUT_TEST,
        2,
        "weakly_exposed",
    )?;
    let missing = finding
        .get("missing")
        .map(ToString::to_string)
        .unwrap_or_default();
    if !missing.contains("Add an assertion that reads `d[\\\"a\\\"]` after the call") {
        return Err(format!("the missing check names the slot: {finding}"));
    }
    Ok(())
}

#[test]
fn an_effect_behind_a_guard_or_a_default_is_not_credited_through_the_result() -> Result<(), String>
{
    rows_read_as(
        &[
            (
                "a print under a loop and a branch",
                "def check(names):\n    bad = 0\n    for name in names:\n        if name.endswith(\"x\"):\n            print(f\"Rejected {name}\")\n            bad = 1\n    return bad\n",
                "Rejected",
                "Refused",
                "from m import check\n\n\ndef test_p():\n    assert check([\"ax\"]) == 1\n",
            ),
            (
                "a print beside argparse and a file",
                "import argparse\n\n\ndef check(argv):\n    parser = argparse.ArgumentParser()\n    parser.add_argument(\"names\", nargs=\"*\")\n    args = parser.parse_args(argv)\n    for name in args.names:\n        with open(name) as handle:\n            if \"KEY\" in handle.read():\n                print(f\"Found {name}\")\n                return 1\n    return 0\n",
                "Found",
                "Seen",
                "from m import check\n\n\ndef test_p(tmp_path):\n    path = tmp_path / \"a\"\n    path.write_text(\"KEY\")\n    assert check([str(path)]) == 1\n",
            ),
            (
                "a local only a print reads",
                "def check(n):\n    x = n\n    print(x)\n    return n\n",
                "x = n",
                "x = n + 1",
                "from m import check\n\n\ndef test_p():\n    assert check(3) == 3\n",
            ),
            (
                "a parameter given a default first",
                "def check(n, d=None):\n    d = d or {}\n    d[\"a\"] = n\n    return n\n",
                "] = n",
                "] = n + 1",
                "from m import check\n\n\ndef test_p():\n    assert check(3) == 3\n",
            ),
            (
                "a dataclass of the test file",
                "def check(d, n):\n    d.a = n\n    return n\n",
                "= n",
                "= n + 1",
                "from dataclasses import dataclass\n\nfrom m import check\n\n\n@dataclass\nclass Obj:\n    a: int = 0\n\n\ndef test_p():\n    assert check(Obj(), 3) == 3\n",
            ),
            (
                "the owner's name holds the word",
                "def fingerprint(data):\n    print(\"old\")\n    return data\n",
                "old",
                "new",
                "from m import fingerprint\n\n\ndef test_p():\n    # the print goes unchecked\n    assert fingerprint(\"a\") == \"a\"\n",
            ),
            (
                "a print that always runs, with its input from setUp",
                "def check(n):\n    print(\"old\")\n    return n + 1\n",
                "old",
                "new",
                "import unittest\n\nfrom m import check\n\n\nclass T(unittest.TestCase):\n    def setUp(self):\n        self.n = 1\n\n    def test_p(self):\n        self.assertEqual(check(self.n), 2)\n",
            ),
            (
                "spaces around the stream keyword",
                "import sys\n\n\ndef check(n):\n    if n > 0:\n        print(\"old\", file = sys.stderr)\n    return n\n",
                "old",
                "new",
                "from m import check\n\n\ndef test_p():\n    assert check(1) == 1\n",
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_guarded_effect_the_test_can_still_see_keeps_exposed() -> Result<(), String> {
    rows_read_as(
        &[
            (
                "the test captures the guarded print",
                "def check(names):\n    bad = 0\n    for name in names:\n        if name.endswith(\"x\"):\n            print(f\"Rejected {name}\")\n            bad = 1\n    return bad\n",
                "Rejected",
                "Refused",
                "from m import check\n\n\ndef test_p(capsys):\n    assert check([\"ax\"]) == 1\n    assert capsys.readouterr().out == \"Rejected ax\\n\"\n",
            ),
            (
                "a class of the test file captures a print that always runs",
                "def check(n):\n    print(\"old\")\n    return n + 1\n",
                "old",
                "new",
                "import io\nimport sys\n\nfrom m import check\n\n\nclass Tape:\n    def __enter__(self):\n        self.kept, sys.stdout = sys.stdout, io.StringIO()\n        return self\n\n    def __exit__(self, *error):\n        self.text = sys.stdout.getvalue()\n        sys.stdout = self.kept\n\n\ndef test_p():\n    with Tape() as tape:\n        assert check(1) == 2\n    assert tape.text == \"old\\n\"\n",
            ),
            (
                "a parameter captures the output",
                "def check(tape):\n    tape.start()\n    print(\"hello\")\n    return tape.stop()\n",
                "hello",
                "howdy",
                "from m import check\nfrom tape import Tape\n\n\ndef test_p():\n    assert check(Tape()) == \"hello\\n\"\n",
            ),
            (
                "the test captures a printed local",
                "def check(n):\n    x = n\n    print(x)\n    return n\n",
                "x = n",
                "x = n + 1",
                "from m import check\n\n\ndef test_p(capsys):\n    assert check(3) == 3\n    assert capsys.readouterr().out == \"3\\n\"\n",
            ),
            (
                "the test hands over the object",
                "def check(n, d=None):\n    if d is None:\n        d = {}\n    d[\"a\"] = n\n    return n\n",
                "] = n",
                "] = n + 1",
                "from m import check\n\n\ndef test_p():\n    d = {}\n    assert check(3, d) == 3\n    assert d == {\"a\": 3}\n",
            ),
            (
                "a dataclass that checks its stores",
                "def check(d, n):\n    d.a = n\n    return n\n",
                "= n",
                "= n + 1",
                "from dataclasses import dataclass\n\nfrom m import check\n\n\n@dataclass\nclass Obj:\n    a: int = 0\n\n    def __setattr__(self, name, value):\n        if value > 3:\n            raise ValueError(value)\n        super().__setattr__(name, value)\n\n\ndef test_p():\n    assert check(Obj(), 3) == 3\n",
            ),
            (
                "an unpacked option names the file",
                "def check(path):\n    with open(path, \"w+\") as handle:\n        if path:\n            print(\"old\", **{\"file\": handle})\n        handle.seek(0)\n        return handle.read()\n",
                "old",
                "new",
                "from m import check\n\n\ndef test_p(tmp_path):\n    assert check(tmp_path / \"o\") == \"old\\n\"\n",
            ),
            (
                "printing the new value changes the object",
                "class Counter:\n    count = 0\n\n    def __str__(self):\n        self.count += 1\n        return \"c\"\n\n\ndef check(n):\n    x = \"value\"\n    print(x)\n    return n.count\n",
                "x = \"value\"",
                "x = n",
                "from m import Counter, check\n\n\ndef test_p():\n    assert check(Counter()) == 0\n",
            ),
            (
                "a dataclass decorator the test file replaces",
                "def check(d, n):\n    d.a = n\n    return n\n",
                "= n",
                "= n + 1",
                "from dataclasses import dataclass\n\nfrom m import check\n\n\ndef dataclass(cls):\n    class Strict(cls):\n        def __setattr__(self, name, value):\n            assert value <= 3\n            super().__setattr__(name, value)\n\n    return Strict\n\n\n@dataclass\nclass Obj:\n    a: int = 0\n\n\ndef test_p():\n    assert check(Obj(), 3) == 3\n",
            ),
        ],
        "exposed",
    )
}
