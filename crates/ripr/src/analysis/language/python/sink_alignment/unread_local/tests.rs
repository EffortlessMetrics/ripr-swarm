#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::unread_locals;
use crate::analysis::language::python::owners_tests::extract_owners;
use std::path::Path;

/// The unread locals of `if size >= 5:` in a function with this body.
fn unread(body: &str, globals: &[String]) -> Result<Vec<String>, String> {
    let source =
        format!("def rows(steps):\n{body}    if size >= 5:\n        return 1\n    return 0\n");
    let owners = extract_owners(Path::new("lib.py"), &source);
    let owner = owners.first().ok_or("rows owner")?;
    Ok(unread_locals(&source, owner, "    if size >= 5:", globals))
}

#[test]
fn a_local_that_never_leaves_the_function_is_not_read_by_a_test() -> Result<(), String> {
    for body in [
        "    size = len(steps)\n",
        "    for size in steps:\n        pass\n",
        "    size = len(steps)\n    print(f\"{size}\")\n",
        "    size = len(steps)\n    if size == 2:\n        return 3\n",
    ] {
        assert_eq!(unread(body, &[])?, ["size"], "{body}");
    }
    Ok(())
}

#[test]
fn a_name_the_function_hands_out_can_be_read() -> Result<(), String> {
    for body in [
        "",
        "    size = len(steps)\n    out = {\"size\": size}\n",
        "    size = len(steps)\n    out = Row(size=size)\n",
        "    size = len(steps)\n    steps.size = size\n",
        "    size = len(steps)\n    print(f\"size={size}\")\n",
        "    size = len(steps)\n    print(f\"{size=}\")\n",
    ] {
        assert!(unread(body, &[])?.is_empty(), "{body}");
    }
    let global = unread("    global size\n    size = 1\n", &["size".to_string()])?;
    assert!(global.is_empty(), "{global:?}");
    Ok(())
}
