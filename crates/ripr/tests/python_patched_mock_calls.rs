//! #23273: the everyday ways to check what a mock was called with read like
//! `assert_called_once_with`, when the function makes that call in one place.
//!
//! `pytest` ran every row on both versions: each credited row fails on the
//! removed line, and the others pass on both.
//!
//! Static evidence only: no row here claims a runtime mutation outcome.

#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn with(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-mock-call-checks-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        for (file, text) in files {
            let file = scratch.0.join(file);
            let folder = file.parent().unwrap_or(Path::new("."));
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            std::fs::write(&file, text).map_err(|error| error.to_string())?;
        }
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of `new`, made from `old`, in a function `f(client, n)` whose
/// other lines are `rest`; `lines` follow `def test_b():` and `c = Mock()`.
fn class_of(old: &str, new: &str, rest: &str, lines: &[&str]) -> Result<String, String> {
    class_in(("client, n", "def test_b():"), old, new, rest, lines)
}

/// [`class_of`], with the parameters of `f` and the lines that open the test.
fn class_in(
    (parameters, head): (&str, &str),
    old: &str,
    new: &str,
    rest: &str,
    lines: &[&str],
) -> Result<String, String> {
    let test = format!(
        "from unittest import mock\nfrom unittest.mock import ANY, Mock, call\n\nfrom pkg.lib import f\n\n\ndef more(c):\n    c.send(1, timeout=5)\n\n\n{head}\n    c = Mock()\n    {}\n",
        lines.join("\n    ")
    );
    let diff = format!(
        "diff --git a/pkg/lib.py b/pkg/lib.py\n--- a/pkg/lib.py\n+++ b/pkg/lib.py\n@@ -2,1 +2,1 @@\n-    {old}\n+    {new}\n"
    );
    let scratch = Scratch::with(&[
        (
            "pyproject.toml",
            "[project]\nname = \"demo\"\nversion = \"0\"\n",
        ),
        ("pkg/__init__.py", ""),
        (
            "pkg/lib.py",
            &format!("def f({parameters}):\n    {new}\n{rest}"),
        ),
        ("tests/test_lib.py", &test),
        ("change.diff", &diff),
    ])?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    match json["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => finding["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "the finding has no class".to_string()),
        _ => Err(format!("expected one finding: {}", json["findings"])),
    }
}

const OLD: &str = "client.send(n, timeout=10)";
const NEW: &str = "client.send(n, timeout=5)";

#[test]
fn a_check_of_the_changed_argument_is_credited_in_each_spelling() -> Result<(), String> {
    for check in [
        "c.send.assert_called_once_with(1, timeout=5)",
        "c.send.assert_called_with(1, timeout=5)",
        "c.send.assert_any_call(1, timeout=5)",
        "c.send.assert_has_calls([mock.call(1, timeout=5)])",
        "c.assert_has_calls([call.send(1, timeout=5)])",
        "assert c.send.call_args == mock.call(1, timeout=5)",
        "assert c.send.call_args.kwargs['timeout'] == 5",
        "assert c.send.call_args[1]['timeout'] == 5",
        "assert c.send.call_args.kwargs == {'timeout': 5}",
        "assert c.send.call_args_list == [mock.call(1, timeout=5)]",
        "assert c.send.call_args_list[0] == mock.call(1, timeout=5)",
        "assert c.mock_calls == [mock.call.send(1, timeout=5)]",
        "assert c.method_calls == [mock.call.send(1, timeout=5)]",
        "_, kwargs = c.send.call_args\n    assert kwargs['timeout'] == 5",
    ] {
        assert_eq!(
            class_of(OLD, NEW, "", &["f(c, 1)", check])?,
            "exposed",
            "{check}"
        );
    }
    for check in [
        "assert c.send.call_args.args == (2, 5)",
        "assert c.send.call_args[0][0] == 2",
    ] {
        assert_eq!(
            class_of(
                "client.send(n, 5)",
                "client.send(n + 1, 5)",
                "",
                &["f(c, 1)", check]
            )?,
            "exposed",
            "{check}"
        );
    }
    // Another method, a guard on the mock and a set return value change nothing.
    assert_eq!(
        class_of(
            OLD,
            NEW,
            "    if client is not None:\n        client.close()\n",
            &[
                "c.send.return_value = 3",
                "f(c, 1)",
                "c.send.assert_called_with(1, timeout=5)"
            ]
        )?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_check_of_another_part_of_the_call_is_not_credited() -> Result<(), String> {
    for check in [
        "assert c.send.call_args.args == (1,)",
        "assert c.send.call_args[0][0] == 1",
        "c.send.assert_called_with(1, timeout=ANY)",
        "assert c.send.call_args == call(1, timeout=ANY)",
        "assert c.send.call_args.kwargs == {'timeout': mock.ANY}",
        "assert c.send.call_args != call(2)",
        "assert c.send.called or c.send.call_args == call(1, timeout=5)",
        "assert len(c.send.call_args_list) == 1",
    ] {
        assert_eq!(
            class_of(OLD, NEW, "", &["f(c, 1)", check])?,
            "weakly_exposed",
            "{check}"
        );
    }
    assert_eq!(
        class_of(
            "client.send(n, a=1, timeout=10)",
            "client.send(n, a=1, timeout=5)",
            "",
            &["f(c, 1)", "assert c.send.call_args.kwargs['a'] == 1"]
        )?,
        "weakly_exposed"
    );
    Ok(())
}

#[test]
fn another_call_of_the_method_may_meet_the_check() -> Result<(), String> {
    let check = "c.send.assert_called_with(1, timeout=5)";
    for rest in [
        "    client.send(n, timeout=5)\n",
        "    other = client\n    other.send(n, timeout=5)\n",
        "    send = client.send\n    send(n, timeout=5)\n",
        "    more(client, n)\n\n\ndef more(c, n):\n    c.send(n, timeout=5)\n",
    ] {
        assert_eq!(
            class_of(OLD, NEW, rest, &["f(c, 1)", check])?,
            "weakly_exposed",
            "{rest}"
        );
    }
    for lines in [
        vec!["f(c, 1)", "c.send(1, timeout=5)", check],
        vec!["f(c, 1)", "more(c)", check],
        vec!["f(c, 1)", "d = c.send", "d(1, timeout=5)", check],
        vec![
            "f(c, 1)",
            "c.send.call_args = call(1, timeout=5)",
            "assert c.send.call_args == call(1, timeout=5)",
        ],
    ] {
        assert_eq!(
            class_of(OLD, NEW, "", &lines)?,
            "weakly_exposed",
            "{lines:?}"
        );
    }
    for lines in [
        vec!["f(c, 1)", "f(c, 2)", "c.send.assert_any_call(2, 5)"],
        vec![
            "for i in range(3):",
            "    f(c, i)",
            "c.send.assert_any_call(2, 5)",
        ],
    ] {
        assert_eq!(
            class_of("client.send(n, 5)", "client.send(n + 1, 5)", "", &lines)?,
            "weakly_exposed",
            "{lines:?}"
        );
    }
    Ok(())
}

/// `f(c, <input>)`, whose call hands on `new` where the old line had `old`.
fn argument_class(old: &str, new: &str, input: &str, check: &str) -> Result<String, String> {
    class_of(
        &format!("client.send({old})"),
        &format!("client.send({new})"),
        "",
        &[&format!("f(c, {input})"), check],
    )
}

#[test]
fn an_argument_with_one_value_on_both_lines_earns_no_credit() -> Result<(), String> {
    for (old, new, input, value) in [
        ("n > 3", "n > 5", "10", "True"),
        ("n + 2", "n * 2", "2", "4"),
        ("max(n, 3)", "min(n, 5)", "4", "4"),
        ("n.lower()", "n.upper()", "'1'", "'1'"),
        ("n / 2", "n // 2", "4", "2"),
    ] {
        for check in [
            format!("c.send.assert_called_once_with({value})"),
            format!("c.send.assert_called_with({value})"),
            format!("assert c.send.call_args.args == ({value},)"),
        ] {
            assert_eq!(
                argument_class(old, new, input, &check)?,
                "weakly_exposed",
                "{old} to {new}: {check}"
            );
        }
    }
    for (old, new, input, value) in [
        ("n > 3", "n > 5", "4", "False"),
        ("n + 2", "n * 2", "3", "6"),
        ("n.lower()", "n.upper()", "'a'", "'A'"),
        ("n.capitalize()", "n.title()", "'a b'", "'A B'"),
        // Python compares these two without rounding.
        ("n", "n + 1", "9007199254740993", "9007199254740994"),
    ] {
        for check in [
            format!("c.send.assert_called_once_with({value})"),
            format!("c.send.assert_called_with({value})"),
        ] {
            assert_eq!(
                argument_class(old, new, input, &check)?,
                "exposed",
                "{old} to {new}: {check}"
            );
        }
    }
    Ok(())
}

const TEST: &str = "def test_b():";

/// Main credits `assert_called_once_with` there, and each test does notice.
#[test]
fn an_input_that_is_not_known_takes_no_credit_away() -> Result<(), String> {
    let check = "c.send.assert_called_once_with(False)";
    for (parameters, head, call) in [
        ("client, n", "N = 4\n\n\ndef test_b():", "f(c, N)"),
        ("client, n=4", TEST, "f(c)"),
        ("client, n", TEST, "f(c, int('4'))"),
        ("client, n", TEST, "f(c, more.__defaults__ or 4)"),
        (
            "client, n",
            "import pytest\n\n\n@pytest.mark.parametrize('x', [1, 4])\ndef test_b(x):",
            "f(c, x)",
        ),
    ] {
        assert_eq!(
            class_in(
                (parameters, head),
                "client.send(n > 3)",
                "client.send(n > 5)",
                "",
                &[call, check]
            )?,
            "exposed",
            "{call}"
        );
    }
    // A default and a constant of the test file are read.
    for (parameters, head, call) in [
        ("client, n", "N = 4\n\n\ndef test_b():", "f(c, N)"),
        ("client, n=4", TEST, "f(c)"),
    ] {
        assert_eq!(
            class_in(
                (parameters, head),
                "client.send(n > 3)",
                "client.send(n > 5)",
                "",
                &[call, "c.send.assert_called_with(False)"]
            )?,
            "exposed",
            "{call}"
        );
    }
    Ok(())
}

#[test]
fn one_value_under_two_names_earns_no_credit() -> Result<(), String> {
    for (parameters, lines) in [
        ("client, n, m=3", vec!["f(c, 3)"]),
        ("client, n, m", vec!["x = object()", "f(c, x, x)"]),
        ("client, n, m=len", vec!["f(c, len)"]),
    ] {
        let value = if lines.len() == 2 {
            "x"
        } else if parameters.ends_with('3') {
            "3"
        } else {
            "len"
        };
        let check = format!("c.send.assert_called_with({value})");
        let mut lines = lines;
        lines.push(&check);
        assert_eq!(
            class_in(
                (parameters, TEST),
                "client.send(n)",
                "client.send(m)",
                "",
                &lines
            )?,
            "weakly_exposed",
            "{parameters}"
        );
    }
    assert_eq!(
        class_in(
            ("client, n, m=4", TEST),
            "client.send(n)",
            "client.send(m)",
            "",
            &["f(c, 3)", "c.send.assert_called_with(4)"]
        )?,
        "exposed"
    );
    Ok(())
}

/// The check under the `if` never runs, and a mock with a signature takes both
/// spellings for one call.
#[test]
fn a_check_that_may_not_tell_the_calls_apart_earns_no_credit() -> Result<(), String> {
    for (old, new, lines) in [
        (
            "client.send(n)",
            "client.send(n + 1)",
            vec![
                "f(c, 1)",
                "if c.send.called is None:\n        c.send.assert_called_with(2)",
            ],
        ),
        (
            "client.send(5)",
            "client.send(n=5)",
            vec![
                "k = mock.create_autospec(Client, instance=True)",
                "f(k, 1)",
                "k.send.assert_called_with(5)",
            ],
        ),
    ] {
        assert_eq!(
            class_in(("client, n", TEST), old, new, "", &lines)?,
            "weakly_exposed",
            "{new}"
        );
    }
    Ok(())
}

/// A rewrite that changes the argument for no input leaves nothing to notice:
/// the check that main credits keeps its credit, and no other gains one.
#[test]
fn a_rewrite_that_never_changes_the_argument_takes_no_credit_away() -> Result<(), String> {
    for (old, new, input, value) in [
        ("n * 2", "2 * n", "4", "8"),
        ("n + 1", "1 + n", "4", "5"),
        ("str(n)", "f'{n}'", "1", "'1'"),
        ("n > 4", "n >= 5", "4", "False"),
    ] {
        for (check, expected) in [
            ("assert_called_once_with", "exposed"),
            ("assert_called_with", "weakly_exposed"),
        ] {
            assert_eq!(
                argument_class(old, new, input, &format!("c.send.{check}({value})"))?,
                expected,
                "{old} to {new}: {check}"
            );
        }
    }
    Ok(())
}

/// Each of these passes on both versions.
#[test]
fn a_check_of_a_changed_or_borrowed_record_earns_no_credit() -> Result<(), String> {
    let old = "client.send(1, timeout=10)";
    let new = "client.send(1, timeout=5,)";
    for lines in [
        // The trailing comma adds no positional argument.
        vec!["f(c, 1)", "assert c.send.call_args.args == (1,)"],
        // The expected value comes from the call itself.
        vec![
            "f(c, 1)",
            "expected = c.send.call_args.kwargs['timeout']",
            "assert c.send.call_args.kwargs['timeout'] == expected",
        ],
        vec![
            "f(c, 1)",
            "made = c.send.call_args",
            "expected = made.kwargs['timeout']",
            "c.send.assert_called_with(1, timeout=expected)",
        ],
        // The test writes what it then reads.
        vec![
            "f(c, 1)",
            "c.send.call_args.kwargs['timeout'] = 99",
            "assert c.send.call_args.kwargs['timeout'] == 99",
        ],
        vec![
            "f(c, 1)",
            "given = c.send.call_args.kwargs",
            "given.update(timeout=99)",
            "assert given['timeout'] == 99",
        ],
    ] {
        assert_eq!(
            class_of(old, new, "", &lines)?,
            "weakly_exposed",
            "{lines:?}"
        );
    }
    // An expected value of the test's own keeps its credit.
    assert_eq!(
        class_of(
            old,
            new,
            "",
            &[
                "f(c, 1)",
                "expected = 5",
                "assert c.send.call_args.kwargs['timeout'] == expected",
            ]
        )?,
        "exposed"
    );
    Ok(())
}

/// A mock with a signature is found however the test binds it.
#[test]
fn a_mock_with_a_signature_bound_by_a_block_earns_no_credit() -> Result<(), String> {
    // A patched name in the test is "cannot tell" before the call is read.
    for (class, lines) in [
        (
            "static_unknown",
            vec![
                "with mock.patch('pkg.lib.api', autospec=True) as k:\n        f(k, 1)",
                "k.send.assert_called_with(n=5)",
            ],
        ),
        (
            "weakly_exposed",
            vec![
                "k: Mock = mock.create_autospec(Client, instance=True)",
                "f(k, 1)",
                "k.send.assert_called_with(n=5)",
            ],
        ),
    ] {
        assert_eq!(
            class_of("client.send(5)", "client.send(n=5)", "", &lines)?,
            class,
            "{lines:?}"
        );
    }
    Ok(())
}

/// The call is made before the function binds the name again, a list in a
/// tuple can grow, and a very large value is not worked out.
#[test]
fn a_value_that_is_not_the_one_the_call_saw_is_not_used() -> Result<(), String> {
    assert_eq!(
        class_of(
            "client.send(n)",
            "client.send(n * 2)",
            "    n = 0\n    return n\n",
            &["f(c, 3)", "c.send.assert_called_once_with(6)"]
        )?,
        "exposed"
    );
    let grown = "([1, 2],)";
    assert_eq!(
        class_of(
            "client.send(n)",
            &format!("client.send({grown})"),
            "",
            &[
                "x = ([1],)",
                "x[0].append(2)",
                "f(c, x)",
                &format!("c.send.assert_called_with({grown})"),
            ]
        )?,
        "weakly_exposed"
    );
    let mut lines = vec!["t0 = (0,)".to_string()];
    lines.extend((1..40).map(|step| format!("t{step} = (t{0}, t{0})", step - 1)));
    lines.extend(["f(c, 1)", "c.send.assert_called_with(2)"].map(str::to_string));
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    assert_eq!(
        class_of("client.send(n)", "client.send(n + 1)", "", &lines)?,
        "exposed"
    );
    Ok(())
}
