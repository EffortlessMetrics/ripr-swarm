#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::propagation_witness"))]
use super::{test_count_pins_pushed_collection, test_counts_pushed_collection_argument};
use crate::analysis::classify::OwnerPinSyntax;
use crate::analysis::facts::build_index;
use std::path::PathBuf;

const OWNER: &str =
    "pub fn log_line(buf: &mut Vec<String>, msg: &str) {\n    buf.push(msg.to_uppercase());\n}\n";

struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the rule holds for `owner` (plus `extra` items) in
/// `src/lib.rs`, with one inline test whose header is `header` and whose
/// body is `body`. The owner is the `log_line`/`add_mark` defined first.
fn follows(owner: &str, extra: &str, header: &str, body: &str) -> Result<bool, String> {
    Ok(judge(owner, extra, header, body)?.0)
}

/// Whether the rule holds, and whether a count read pins the push.
fn judge(owner: &str, extra: &str, header: &str, body: &str) -> Result<(bool, bool), String> {
    let source = format!(
        "{owner}{extra}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{header}\n    fn t() {{\n{body}    }}\n}}\n"
    );
    let root = Root(crate::analysis::facts::drop_in::temp_workspace(
        "collection-out-parameter",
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
        .filter(|function| function.body.contains(".push("))
        .min_by_key(|function| function.start_line)
        .ok_or("owner")?;
    let test = index
        .tests()
        .iter()
        .find(|test| test.name == "t")
        .ok_or("test")?;
    let receiver = "buf";
    let syntax = OwnerPinSyntax::default();
    Ok((
        test_counts_pushed_collection_argument(receiver, owner, &index, test, &syntax),
        test_count_pins_pushed_collection(receiver, owner, &index, test, &syntax),
    ))
}

const TEST: &str = "    #[test]";
const CALL: &str = "        let mut b = Vec::new();\n        log_line(&mut b, \"hi\");\n";

#[test]
fn count_reads_of_a_fresh_vector_or_string_are_followed() -> Result<(), String> {
    assert!(follows(
        OWNER,
        "",
        TEST,
        &format!("{CALL}        assert_eq!(b.len(), 1);\n")
    )?);
    assert!(follows(
        OWNER,
        "",
        TEST,
        &format!("{CALL}        assert!(!b.is_empty());\n")
    )?);
    let string =
        "pub fn add_mark(buf: &mut String, c: char) {\n    buf.push(c.to_ascii_uppercase());\n}\n";
    assert!(follows(
        string,
        "",
        TEST,
        "        let mut s = String::default();\n        add_mark(&mut s, 'a');\n        assert_eq!(s.len(), 1);\n"
    )?);
    Ok(())
}

#[test]
fn reads_calls_and_statements_that_break_the_straight_line_are_refused() -> Result<(), String> {
    for body in [
        // A read of the contents is not this rule's to grade.
        format!("{CALL}        assert_eq!(b.len(), 1);\n        assert_eq!(b[0], \"HI\");\n"),
        format!("{CALL}        assert_eq!(b, vec![\"HI\".to_string()]);\n"),
        // An inner attribute may remove the body.
        format!("        #![cfg(any())]\n{CALL}        assert_eq!(b.len(), 1);\n"),
        // A final contents check written without `;` is the tail.
        format!("{CALL}        assert_eq!(b.len(), 1);\n        assert_eq!(b[0], \"HI\")\n"),
        // An attribute may remove the check.
        format!("{CALL}        #[cfg(any())]\n        assert_eq!(b.len(), 1);\n"),
        // A return or branch between the definition and the read.
        "        let mut b = Vec::new();\n        log_line(&mut b, \"hi\");\n        if b.capacity() > 99 {\n            return;\n        }\n        assert_eq!(b.len(), 1);\n".to_string(),
        "        let mut b = Vec::new();\n        log_line(&mut b, \"hi\");\n        let _ = 1;\n        assert_eq!(b.len(), 1);\n".to_string(),
        "        let mut b = Vec::new();\n        return;\n        log_line(&mut b, \"hi\");\n        assert_eq!(b.len(), 1);\n".to_string(),
        // A second call, an owner passed as a value, another argument
        // naming the vector.
        format!("{CALL}        log_line(&mut b, \"again\");\n        assert_eq!(b.len(), 2);\n"),
        "        let mut b = Vec::new();\n        let f = log_line;\n        f(&mut b, \"hi\");\n        assert_eq!(b.len(), 1);\n".to_string(),
        "        let mut b = Vec::new();\n        log_line(&mut b, &b.len().to_string());\n        assert_eq!(b.len(), 1);\n".to_string(),
        // The namesake in another module.
        "        let mut b = Vec::new();\n        other::log_line(&mut b, \"hi\");\n        assert_eq!(b.len(), 1);\n".to_string(),
    ] {
        // The namesake module only where the body names it: its mere
        // presence already refuses the bare call, which would make every
        // other case here pass for the wrong reason.
        let other = "\npub mod other {\n    pub fn log_line(buf: &mut Vec<String>, msg: &str) {\n        let _ = (buf, msg);\n    }\n}\n";
        let extra = if body.contains("other::") { other } else { "" };
        if follows(OWNER, extra, TEST, &body)? {
            return Err(format!("must refuse:\n{body}"));
        }
    }
    Ok(())
}

#[test]
fn gated_tests_shadowed_buffers_and_skippable_pushes_are_refused() -> Result<(), String> {
    let read = format!("{CALL}        assert_eq!(b.len(), 1);\n");
    for header in [
        "    #[test]\n    #[ignore]",
        "    #[test]\n    #[should_panic]",
        "    #[test]\n    #[cfg(unix)]",
        // An attribute macro may replace the body; an async test needs
        // another harness.
        "    #[test]\n    #[skip_me]",
        "    #[tokio::test]\n    async",
    ] {
        if follows(OWNER, "", header, &read)? {
            return Err(format!("must refuse the test header:\n{header}"));
        }
    }
    // A file-level type named like the std vector.
    if follows(OWNER, "\npub struct Vec<T>(T);\n", TEST, &read)? {
        return Err("must refuse a shadowed Vec".to_string());
    }
    for owner in [
        "pub fn log_line(buf: &mut Vec<String>, msg: &str, skip: bool) {\n    buf.push(if skip { return } else { msg.to_uppercase() });\n}\n",
        "pub fn log_line(buf: &mut Vec<String>, msg: &str) {\n    buf.push(format!(\"{msg}\"));\n}\n",
        "pub fn log_line(buf: &mut Vec<String>, msg: &str) {\n    buf.push({ msg.to_uppercase() });\n}\n",
        // Never polled by the test, so nothing is pushed.
        "pub async fn log_line(buf: &mut Vec<String>, msg: &str) {\n    buf.push(msg.to_uppercase());\n}\n",
    ] {
        if follows(owner, "", TEST, &read)? {
            return Err(format!("must refuse the owner:\n{owner}"));
        }
    }
    Ok(())
}

#[test]
fn only_an_exact_nonzero_count_pins_the_push() -> Result<(), String> {
    for read in [
        "assert_eq!(b.len(), 1);",
        "assert_eq!(1, b.len());",
        "assert_eq!(b.len(), 12);",
    ] {
        if judge(OWNER, "", TEST, &format!("{CALL}        {read}\n"))? != (true, true) {
            return Err(format!("must be followed and pin the push: {read}"));
        }
    }
    for read in [
        "assert_ne!(b.len(), 2);",
        "assert!(!b.is_empty());",
        "assert_eq!(b.len(), 0);",
        "assert_eq!(b.len(), 1, \"one line\");",
        "assert!(b.len() < 3);",
    ] {
        if judge(OWNER, "", TEST, &format!("{CALL}        {read}\n"))? != (true, false) {
            return Err(format!("must be followed without pinning the push: {read}"));
        }
    }
    Ok(())
}
