//! #18863: which related calls give the old and the new push one value.

use super::pushed_payload_agrees_at_every_call;
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::facts::build_index;
use std::path::PathBuf;

struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const OWNER: &str = "pub struct Bag(pub Vec<u32>);\npub fn add(v: &mut Vec<u32>, x: u32) {\n    v.push(x + 2);\n}\n";

/// Whether the pushes `before` and `v.push(x + 2)` agree at every call the
/// inline tests with `bodies` make. `owner` holds the changed `add`.
fn agrees_in(owner: &str, before: &str, bodies: &[&str]) -> Result<bool, String> {
    let tests: String = bodies
        .iter()
        .enumerate()
        .map(|(at, body)| format!("    #[test]\n    fn t{at}() {{\n{body}\n    }}\n"))
        .collect();
    let source = format!("{owner}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}}}\n");
    let root = Root(crate::analysis::facts::drop_in::temp_workspace(
        "agreeing-payload",
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("src/lib.rs", &source),
        ],
    )?);
    let index = build_index(&root.0, &[PathBuf::from("src/lib.rs")])?;
    let owner = index
        .functions()
        .iter()
        .find(|function| function.name == "add")
        .ok_or("owner")?;
    let tests: Vec<_> = index.tests().iter().collect();
    Ok(pushed_payload_agrees_at_every_call(
        Some(before),
        "v.push(x + 2)",
        owner,
        &index,
        &tests,
        &OwnerPinSyntax::default(),
    ))
}

fn agrees(before: &str, body: &str) -> Result<bool, String> {
    agrees_in(OWNER, before, &[body])
}

const OLD: &str = "    v.push(x * 2);";

#[test]
fn one_literal_call_where_both_pushes_give_one_value_agrees() -> Result<(), String> {
    for body in [
        // The owner parameter's own name, a field of a local, another name.
        "        let mut v = Vec::new();\n        add(&mut v, 2);\n        assert_eq!(v, vec![4]);",
        "        let mut b = Bag(Vec::new());\n        add(&mut b.0, 2);\n        assert_eq!(b.0, vec![4]);",
        "        let mut b = Bag(Vec::new());\n        add(&mut b.0, 2);\n        assert_eq!(vec![4], b.0);",
        "        let mut out = vec![1];\n        add(&mut out, 2);\n        assert_eq!(out[1], 4);",
        // The call sits in a nested block; it is still the only call.
        "        let mut v = Vec::new();\n        {\n            add(&mut v, 2);\n        }\n        assert_eq!(v, vec![4]);",
    ] {
        assert!(agrees(OLD, body)?, "{body}");
    }
    Ok(())
}

#[test]
fn a_call_that_separates_the_pushes_does_not_agree() -> Result<(), String> {
    for body in [
        "        let mut v = Vec::new();\n        add(&mut v, 3);\n        assert_eq!(v, vec![5]);",
        "        let mut b = Bag(Vec::new());\n        add(&mut b.0, 0);\n        assert_eq!(b.0, vec![2]);",
    ] {
        assert!(!agrees(OLD, body)?, "{body}");
    }
    // One separating test among agreeing ones is enough.
    assert!(!agrees_in(
        OWNER,
        OLD,
        &[
            "        let mut v = Vec::new();\n        add(&mut v, 2);\n        assert_eq!(v, vec![4]);",
            "        let mut v = Vec::new();\n        add(&mut v, 3);\n        assert_eq!(v, vec![5]);",
        ],
    )?);
    Ok(())
}

#[test]
fn a_call_the_reading_cannot_evaluate_does_not_agree() -> Result<(), String> {
    for body in [
        // An argument that is not a literal.
        "        let n = 2;\n        let mut v = Vec::new();\n        add(&mut v, n);\n        assert_eq!(v, vec![4]);",
        // Two calls, or a second mention of the owner.
        "        let mut v = Vec::new();\n        add(&mut v, 2);\n        add(&mut v, 3);\n        assert_eq!(v.len(), 2);",
        "        let f = add;\n        let mut v = Vec::new();\n        add(&mut v, 2);\n        f(&mut v, 3);\n        assert_eq!(v.len(), 2);",
        // No direct call at all.
        "        let v = vec![4];\n        assert_eq!(v, vec![4]);",
        // The call is only inside a macro's tokens.
        "        let mut v = Vec::new();\n        assert_eq!(add(&mut v, 2), ());\n        assert_eq!(v, vec![4]);",
    ] {
        assert!(!agrees(OLD, body)?, "{body}");
    }
    // A payload outside built-in integer arithmetic is not folded.
    assert!(!agrees(
        "    v.push(x.pow(2));",
        "        let mut v = Vec::new();\n        add(&mut v, 2);\n        assert_eq!(v, vec![4]);",
    )?);
    // No baseline push, and no related test.
    let index_free = agrees_in(OWNER, OLD, &[])?;
    assert!(!index_free);
    Ok(())
}

#[test]
fn an_owner_that_does_more_than_push_does_not_agree() -> Result<(), String> {
    let guarded = "pub fn add(v: &mut Vec<u32>, x: u32) {\n    if x > 1 {\n        v.push(x + 2);\n    }\n}\n";
    assert!(!agrees_in(
        guarded,
        "        v.push(x * 2);",
        &[
            "        let mut v = Vec::new();\n        add(&mut v, 2);\n        assert_eq!(v, vec![4]);"
        ],
    )?);
    Ok(())
}
