#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! A local bound once to the owner's class is a receiver even when the test
//! constructs the class again elsewhere (#17495).
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::sink_alignment::parse_test_function_scope;
use super::{
    body_calls_method_on_owner_bound_receiver, owner_method_bound_locals,
    owner_method_called_locals,
};
use std::path::Path;

const OWNER: &str = "class Version:\n    def __init__(self, patch, pre=None):\n        self.patch = patch\n        self.pre = pre\n\n    def bump_pre(self, token):\n        return Version(self.patch, \"1\")\n";

fn bound_locals(test_body: &str) -> Result<Vec<String>, String> {
    locals_read_by(test_body, false)
}

/// The one-binding list, or with `called` the list that also admits a local
/// rebuilt from the class (#20533).
fn locals_read_by(test_body: &str, called: bool) -> Result<Vec<String>, String> {
    let owners = extract_owners(Path::new("src/ver.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Version.bump_pre")
        .ok_or("expected the bump_pre owner")?;
    let source = format!("from src.ver import Version\n\n\ndef test_bump():\n{test_body}");
    let tests = extract_tests(Path::new("tests/test_ver.py"), &source);
    let [test] = tests.as_slice() else {
        return Err("expected one test".into());
    };
    let read = if called {
        owner_method_called_locals
    } else {
        owner_method_bound_locals
    };
    Ok(read(test, owner, "Version", "bump_pre"))
}

#[test]
fn a_second_construction_of_the_class_keeps_the_receiver_bound() -> Result<(), String> {
    let expected_local = "    v = Version(5)\n    expected = Version(5, \"1\")\n    assert v.bump_pre(\"\") == expected\n";
    assert_eq!(bound_locals(expected_local)?, vec!["v".to_string()]);
    let inline_expected = "    v = Version(5)\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n";
    assert_eq!(bound_locals(inline_expected)?, vec!["v".to_string()]);
    assert!(body_calls_method_on_owner_bound_receiver(
        expected_local,
        "Version",
        "bump_pre"
    ));
    Ok(())
}

#[test]
fn a_construction_bound_to_another_local_is_not_the_receiver() -> Result<(), String> {
    // `expected` holds the class but the method runs on `v`, a Legacy.
    let other_receiver = "    v = Legacy()\n    expected = Version(5, \"1\")\n    assert v.bump_pre(\"\") == expected\n";
    assert!(bound_locals(other_receiver)?.is_empty());
    assert!(!body_calls_method_on_owner_bound_receiver(
        other_receiver,
        "Version",
        "bump_pre"
    ));
    Ok(())
}

fn rebound_reads_bound(rebinding: &str) -> Result<bool, String> {
    let body = format!(
        "    v = Version(5)\n{rebinding}    assert v.bump_pre(\"\") == Version(6, \"1\")\n"
    );
    let locals = !locals_read_by(&body, true)?.is_empty();
    let relation = body_calls_method_on_owner_bound_receiver(&body, "Version", "bump_pre");
    if locals != relation {
        return Err(format!("the two readers disagree on {body:?}"));
    }
    Ok(relation)
}

#[test]
fn a_local_rebuilt_from_the_same_class_stays_bound() -> Result<(), String> {
    for rebinding in [
        "    v = Version(6)\n",
        "    assert v.bump_pre(\"\") == Version(5, \"1\")\n    v = Version(\n        6,\n        pre=None,\n    )\n",
        "    assert isinstance(v, Version)\n    v = Version(6)\n",
    ] {
        assert!(rebound_reads_bound(rebinding)?, "rebuilt by {rebinding:?}");
    }
    Ok(())
}

/// An expected repr leaves a rebuilt local bound too (#22161), unless a writer
/// of the file takes its target from data.
#[test]
fn a_mention_keeps_a_rebuilt_local_bound() -> Result<(), String> {
    let body = |target: &str| {
        format!(
            "    setattr(clock, {target}, 1)\n    v = Version(5)\n    assert repr(v) == \"Version(major=5)\"\n    v = Version(6)\n    assert v.bump_pre(\"\") == Version(6, \"1\")\n"
        )
    };
    assert_eq!(
        locals_read_by(&body("\"now\""), true)?,
        vec!["v".to_string()]
    );
    assert!(locals_read_by(&body("name"), true)?.is_empty());
    Ok(())
}

/// A rebuilt local names the class at every call but not one instance, so the
/// list that state and effect readers use leaves it out: `v.add(5); v =
/// Cls(); assert v.total == 0` reads an instance the call never ran on.
#[test]
fn a_rebuilt_local_is_not_one_instance_for_state_readers() -> Result<(), String> {
    let body = "    v = Version(5)\n    v = Version(6)\n    assert v.bump_pre(\"\") == Version(6, \"1\")\n";
    assert_eq!(locals_read_by(body, true)?, vec!["v".to_string()]);
    assert!(bound_locals(body)?.is_empty());
    Ok(())
}

#[test]
fn a_local_rebound_to_anything_else_is_not_a_receiver() -> Result<(), String> {
    for rebinding in [
        "    v = Legacy()\n",
        "    v = Version(6); v = Version(7)\n",
        "    w = 1; v = Version(6)\n",
        "    (v) = Version(6)\n",
        "    (v) = Version(6)\n    text = \"\"\"\n    v = Version(7)\n    \"\"\"\n",
        "    ( ( v ) ) = Version(6)\n    d = dict(\n    v=1)\n",
        "    v \\\n        = Version(6)\n    d = dict(\n    v=1)\n",
        "    (\n        v\n    ) = Version(6)\n    d = dict(\n    v=1)\n",
        "    (\n    v) = Version(6)\n    d = dict(\n    v=1)\n",
        "    d = dict(\n    v=1)\n    v = Version(6)\n",
        "    v = Version(6)\n    w = 1; x = 2\n",
        "    v = MagicMock()\n",
        "    v = Mock(spec=Version)\n",
        "    v = make_version()\n",
        "    v = Version\n",
        "    v = Version(6).bumped\n",
        "    v = Version(6)()\n",
        "    v = Version(6) if flag else Legacy()\n",
        "    v = Version(6) or Legacy()\n",
        "    v = factory().Version(6)\n",
        "    w = v = Version(6)\n",
        "    v, w = Legacy(), 1\n",
        "    v: object = Legacy()\n",
        "    v += 1\n",
        "    del v\n",
        "    (v := Legacy())\n",
        "    if flag:\n        v = Legacy()\n",
        "    if flag:\n        v = Version(6)\n",
        "    for x in xs:\n        v = Version(x)\n",
        "    while flag:\n        v = Version(6)\n",
        "    with ctx():\n        v = Version(6)\n",
        "    try:\n        v = Version(6)\n    except ValueError:\n        pass\n",
        "    for v in others:\n        pass\n",
        "    with ctx() as (v, w):\n        pass\n",
        "    match other:\n        case [v]:\n            pass\n",
        "    from helpers import v\n",
        "    def swap():\n        nonlocal v\n        v = Legacy()\n    swap()\n",
        "    other = 0\n    def swap():\n        nonlocal other, v\n        v = Legacy()\n    swap()\n",
        "    other = 0\n    class Swap:\n        nonlocal other, v\n        v = Legacy()\n",
        "    def swap():\n        global other, Version\n        Version = Legacy\n    swap()\n    v = Version(6)\n",
        "    from alt import Version\n    v = Version(6)\n    Version = 1\n",
        "    Version = Legacy\n    v = Version(6)\n",
        "    Version, other = Legacy, 1\n    v = Version(6)\n",
        "    [Version] = [Legacy]\n    v = Version(6)\n",
        "    for Version in kinds:\n        pass\n    v = Version(6)\n",
        "    from legacy import Legacy as Version\n    v = Version(6)\n    Version = 1\n",
    ] {
        assert!(!rebound_reads_bound(rebinding)?, "rebound by {rebinding:?}");
    }
    Ok(())
}

/// Locals bound to the owner's class by a test module with `prelude` between
/// the import and the test (#19072).
fn bound_locals_after(prelude: &str) -> Result<Vec<String>, String> {
    let owners = extract_owners(Path::new("src/ver.py"), OWNER);
    let owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "Version.bump_pre")
        .ok_or("expected the bump_pre owner")?;
    let source = format!(
        "import src.ver as ver\nfrom src.ver import Version\n\n{prelude}\n\ndef test_bump():\n    v = Version(5)\n    assert v.bump_pre(\"\") == 1\n"
    );
    let tests = extract_tests(Path::new("tests/test_ver.py"), &source);
    let [test] = tests.as_slice() else {
        return Err("expected one test".into());
    };
    Ok(owner_method_bound_locals(
        test, owner, "Version", "bump_pre",
    ))
}

#[test]
fn an_unrebound_class_name_keeps_the_receiver_bound() -> Result<(), String> {
    // Controls: nothing rebinds `Version`; an unrelated class beside it does not.
    assert_eq!(bound_locals_after("")?, vec!["v".to_string()]);
    let sibling = "class Other:\n    def bump_pre(self, token):\n        return 1\n";
    assert_eq!(bound_locals_after(sibling)?, vec!["v".to_string()]);
    // A docstring that names the class is no write, also in a module that
    // writes some namespace (#21329).
    let docstring = "import sys\n\nsetattr(sys, \"flag\", 1)\n\n\ndef helper():\n    \"\"\"The Version is built here.\"\"\"  # noqa\n";
    assert_eq!(bound_locals_after(docstring)?, vec!["v".to_string()]);
    // An expected repr or an error message that names the class is no write
    // either (#22161).
    for mention in [
        "def check_repr():\n    assert repr(Version(1)) == \"Version(major=1, minor=0)\"\n",
        "def check_error():\n    with raises(TypeError, match=\"Version is frozen\"):\n        Version()\n",
    ] {
        let prelude = format!("import sys\n\nsetattr(sys, \"flag\", 1)\n\n\n{mention}");
        assert_eq!(
            bound_locals_after(&prelude)?,
            vec!["v".to_string()],
            "{mention}"
        );
    }
    Ok(())
}

#[test]
fn fixture_bodies_used_with_body_calls_parse_for_shadow_guard() -> Result<(), String> {
    for body in [
        "    v = Version(5)\n    expected = Version(5, \"1\")\n    assert v.bump_pre(\"\") == expected\n",
        "    v = Version(5)\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n",
        "    v = Legacy()\n    expected = Version(5, \"1\")\n    assert v.bump_pre(\"\") == expected\n",
        "    v = Version(5)\n    v = Version(6)\n    assert v.bump_pre(\"\") == Version(6, \"1\")\n",
        "    v = Version(5)\n    def check(v):\n        return v.bump_pre(\"\")\n    assert check(Legacy()) == Version(5, \"1\")\n",
        "    v = Version(5)\n    def check(other):\n        return v.bump_pre(\"\")\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n",
    ] {
        if parse_test_function_scope(body).is_none() {
            return Err(format!(
                "pattern-3 shadow guard must parse fixture bodies; unparsable snippet: {body:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_nested_function_parameter_shadowing_the_bound_local_is_not_a_receiver() -> Result<(), String> {
    let shadowed = "    v = Version(5)\n    def check(v):\n        return v.bump_pre(\"\")\n    assert check(Legacy()) == Version(5, \"1\")\n";
    assert!(bound_locals(shadowed)?.is_empty());
    assert!(!body_calls_method_on_owner_bound_receiver(
        shadowed, "Version", "bump_pre"
    ));
    let unshadowed = "    v = Version(5)\n    def check(other):\n        return v.bump_pre(\"\")\n    assert v.bump_pre(\"\") == Version(5, \"1\")\n";
    assert_eq!(bound_locals(unshadowed)?, vec!["v".to_string()]);
    assert!(body_calls_method_on_owner_bound_receiver(
        unshadowed, "Version", "bump_pre"
    ));
    Ok(())
}

#[test]
fn a_rebound_class_name_binds_no_receiver() -> Result<(), String> {
    let rebindings = [
        "class Other:\n    pass\n\nVersion = Other\n",
        "class Version:\n    def bump_pre(self, token):\n        return 1\n",
        "Version = lambda *args: None\n",
        "def Version():\n    return None\n",
        "globals()[\"Version\"] = dict\n",
        "import sys\n\nsetattr(\n    sys.modules[__name__],\n    \"Version\",\n    dict,\n)\n",
        "exec(\n    \"Version = dict\"\n)\n",
        "from unittest.mock import patch\n\npatch(\"src.ver.Version\", dict).start()\n",
        "for name in \"Other Version\".split():\n    globals()[name] = dict\n",
        "ver.Version = dict\n",
        "from os.path import *\n",
        "class Other:\n    pass\n\n(Version := Other)\n",
        "class Other:\n    pass\n\nif (Version := Other):\n    pass\n",
        "class Other:\n    pass\n\n[(Version := Other) for _ in range(1)]\n",
    ];
    for prelude in rebindings {
        assert!(
            bound_locals_after(prelude)?.is_empty(),
            "a module that does `{prelude}` rebinds the class name"
        );
    }
    Ok(())
}

#[test]
fn a_line_break_or_blank_the_line_scans_do_not_read_is_found() {
    for body in [
        "x = 1\rv = Version()\n",
        "\x0cv = Version()\n",
        "v\x0c= Version()\n",
        "v\u{a0}= Version()\n",
        "s = '\u{2028}'\n",
        "s = '\x1b'\n",
    ] {
        assert!(super::has_unread_line_break_or_blank(body), "{body:?}");
    }
    for body in [
        "v = Version()\r\n\tw = 'caf\u{e9}'\n",
        "v = Version()  # \u{1f600}\n",
    ] {
        assert!(!super::has_unread_line_break_or_blank(body), "{body:?}");
    }
}
