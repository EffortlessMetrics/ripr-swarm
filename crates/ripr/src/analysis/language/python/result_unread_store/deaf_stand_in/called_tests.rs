#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A changed argument of a call on a mock (#23232; RIPR-SPEC-0238).

use crate::analysis::language::python::classify::classify_change_with_source;
use crate::analysis::language::python::owners_tests::{extract_owners, extract_tests};
use crate::domain::ExposureClass;
use std::path::Path;

/// The class of `client.send(n, timeout=5)` made `timeout=10` when the test
/// file holds `head` and one test with `body`.
fn class_of(head: &str, body: &str) -> Result<ExposureClass, String> {
    let line = "    client.send(n, timeout=10)";
    let source = format!("def f(client, n):\n{line}\n    return True\n");
    let test = format!(
        "{head}\nfrom lib import f\n\n\ndef test_a():\n    {}\n",
        body.replace('\n', "\n    ")
    );
    classify_change_with_source(
        Path::new("lib.py"),
        2,
        line,
        Some("    client.send(n, timeout=5)"),
        &extract_owners(Path::new("lib.py"), &source),
        &extract_tests(Path::new("tests/test_lib.py"), &test),
        Some(&source),
    )
    .map(|finding| finding.class)
    .ok_or_else(|| "changed line should classify".to_string())
}

const MOCK: &str = "from unittest.mock import AsyncMock, MagicMock, Mock";
const WITH_SEND: &str =
    "from unittest.mock import Mock\n\n\ndef send(n, timeout):\n    assert timeout == 5\n";
const WITH_CLIENT: &str = "from fakes import Client\nfrom unittest.mock import Mock";

#[test]
fn a_check_that_a_mock_was_called_tells_no_argument() -> Result<(), String> {
    for (head, body) in [
        (
            MOCK,
            "c = Mock()\nassert f(c, 1) is True\nc.send.assert_called_once()",
        ),
        (
            MOCK,
            "c = Mock()\nassert f(c, 1) is True\nc.send.assert_called()",
        ),
        (
            MOCK,
            "c = MagicMock()\nassert f(c, 1) is True\nassert c.send.called",
        ),
        (
            MOCK,
            "c = Mock()\nassert f(client=c, n=1) is True\nassert c.send.call_count == 1",
        ),
        (
            MOCK,
            "c = Mock()\nassert f(c, 1) is True\nc.close.assert_not_called()",
        ),
        (
            MOCK,
            "c = Mock()\nc.send.return_value = 3\nassert f(c, 1) is True\nassert c.send.called",
        ),
        (
            "from unittest import mock",
            "c = mock.Mock()\nassert f(c, 1) is True\nassert c.send.called",
        ),
        // Neither reaches the arguments of `send` (#23305).
        (
            WITH_SEND,
            "c = Mock(side_effect=send)\nassert f(c, 1) is True\nassert c.send.called",
        ),
        (
            WITH_CLIENT,
            "c = Mock(spec=Client)\nassert f(c, 1) is True\nassert c.send.called",
        ),
    ] {
        assert_eq!(
            class_of(head, body)?,
            ExposureClass::WeaklyExposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn any_other_use_of_the_mock_keeps_the_credit() -> Result<(), String> {
    for (head, body) in [
        (
            MOCK,
            "c = Mock()\nassert f(c, 1) is True\nc.send.assert_called_once_with(1, timeout=5)",
        ),
        (
            MOCK,
            "c = Mock()\nassert f(c, 1) is True\nassert c.send.call_args.kwargs['timeout'] == 5",
        ),
        (
            MOCK,
            "c = Mock()\nassert f(c, 1) is True\nassert c.send.called\ncheck(c)",
        ),
        (
            WITH_SEND,
            "c = Mock()\nc.send.side_effect = send\nassert f(c, 1) is True\nassert c.send.called",
        ),
        (
            WITH_CLIENT,
            "c = Mock()\nc = Client()\nassert f(c, 1) is True\nassert c.send.called",
        ),
        (
            MOCK,
            "c = Mock()\nd = c\nassert f(c, 1) is True\nd.send.assert_called_once_with(1, timeout=5)",
        ),
        (
            "from fakes import Mock",
            "c = Mock()\nassert f(c, 1) is True\nassert c.send.called",
        ),
        (
            "from fakes import Client",
            "c = Client()\nassert f(c, 1) is True\nassert c.send.called",
        ),
        (
            "from unittest.mock import Mock\n\n\nclass Mock(Mock):\n    pass\n",
            "c = Mock()\nassert f(c, 1) is True\nassert c.send.called",
        ),
    ] {
        assert_eq!(
            class_of(head, body)?,
            ExposureClass::Exposed,
            "{head} {body}"
        );
    }
    Ok(())
}

#[test]
fn an_argument_that_raises_for_the_tested_value_keeps_the_credit() -> Result<(), String> {
    for (old, new, passed, class) in [
        ("n", "n + 1", "1", ExposureClass::WeaklyExposed),
        ("n", "n + 1", "'a'", ExposureClass::Exposed),
        ("n[\"a\"]", "n[\"b\"]", "{'a': 1}", ExposureClass::Exposed),
        ("n", "n[0]", "1", ExposureClass::Exposed),
        ("n", "n.name", "1", ExposureClass::Exposed),
        ("n // 2", "n // 0", "1", ExposureClass::Exposed),
        ("\"%s\" % n", "\"%d\" % n", "'a'", ExposureClass::Exposed),
        ("n", "m", "1", ExposureClass::Exposed),
        // A mock takes one more argument, or another name.
        ("n", "n, 3", "1", ExposureClass::WeaklyExposed),
        ("n, limit=3", "n, size=3", "1", ExposureClass::WeaklyExposed),
    ] {
        let line = format!("    client.send({new})");
        let source = format!("def f(client, n):\n{line}\n    return True\n");
        let test = format!(
            "{MOCK}\nfrom lib import f\n\n\ndef test_a():\n    c = Mock()\n    assert f(c, {passed}) is True\n    assert c.send.called\n"
        );
        let found = classify_change_with_source(
            Path::new("lib.py"),
            2,
            &line,
            Some(&format!("    client.send({old})")),
            &extract_owners(Path::new("lib.py"), &source),
            &extract_tests(Path::new("tests/test_lib.py"), &test),
            Some(&source),
        )
        .map(|finding| finding.class)
        .ok_or_else(|| "changed line should classify".to_string())?;
        assert_eq!(found, class, "{old} to {new} with {passed}");
    }
    Ok(())
}
