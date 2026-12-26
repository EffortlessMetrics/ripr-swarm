//! #21720: an exact check of a returned error notices a changed literal, text
//! or `format!` in that error.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether both findings on `old` to `new` in `pick`'s `return Err(..);` read
/// exposed under the test `body`. `{payload}` marks the error in `owner`.
fn exposed(owner: &str, [old, new]: [&str; 2], body: &str) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-error-payload-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let source = format!(
        "{}\n#[cfg(test)]\nmod t {{\n    use super::*;\n    #[test]\n    fn exact() {{\n        {body}\n    }}\n}}\n",
        owner.replace("{payload}", new)
    );
    let (at, template) = owner
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("{payload}"))
        .ok_or("no payload line")?;
    let line = at + 1;
    let (before, after) = (
        template.replace("{payload}", old),
        template.replace("{payload}", new),
    );
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source.clone()),
        (
            "diff.patch",
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{before}\n+{after}\n"
            ),
        ),
    ] {
        let path = fixture.0.join(relative);
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| format!("write {relative}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let classes: Vec<_> = output
        .findings
        .iter()
        .filter(|finding| {
            matches!(
                finding.probe.family,
                ProbeFamily::ReturnValue | ProbeFamily::ErrorPath
            )
        })
        .map(|finding| finding.class == ExposureClass::Exposed)
        .collect();
    match classes.as_slice() {
        [first, second] if first == second => Ok(*first),
        other => Err(format!("{other:?} for {body}")),
    }
}

/// `pick` with the error type `kind`.
fn pick(kind: &str) -> String {
    format!(
        "pub fn pick(n: u32) -> Result<u32, {kind}> {{\n    if n > 9 {{\n        return Err({{payload}});\n    }}\n    Ok(n)\n}}\n"
    )
}

const SCALAR: [&str; 2] = ["1", "2"];
const STR: [&str; 2] = ["\"a\"", "\"b\""];
const OWNED: [&str; 2] = ["\"a\".to_string()", "\"b\".to_string()"];
const BUILT: [&str; 2] = ["format!(\"a {n}\")", "format!(\"b {n}\")"];

#[test]
fn an_exact_check_of_the_error_notices_its_value() -> Result<(), String> {
    for (kind, change, body) in [
        ("u8", SCALAR, "assert_eq!(pick(10), Err(1));"),
        ("u8", SCALAR, "assert_eq!(pick(10).unwrap_err(), 1);"),
        ("u8", SCALAR, "assert!(pick(10) == Err(1));"),
        ("&'static str", STR, "assert_eq!(pick(10), Err(\"a\"));"),
        (
            "&'static str",
            STR,
            "assert_eq!(pick(10).unwrap_err(), \"a\");",
        ),
        (
            "String",
            OWNED,
            "assert_eq!(pick(10), Err(\"a\".to_string()));",
        ),
        ("String", OWNED, "assert_eq!(pick(10).unwrap_err(), \"a\");"),
        (
            "String",
            OWNED,
            "assert_eq!(pick(10).unwrap_err().to_string(), \"a\");",
        ),
        (
            "String",
            BUILT,
            "assert_eq!(pick(10), Err(\"a 10\".to_string()));",
        ),
        (
            "String",
            BUILT,
            "assert_eq!(pick(10).unwrap_err(), \"a 10\");",
        ),
        (
            "String",
            BUILT,
            "assert_eq!(pick(10).unwrap_err().to_string(), \"a 10\");",
        ),
        (
            "String",
            BUILT,
            "assert_eq!(pick(10).expect_err(\"over\"), \"a 10\");",
        ),
        (
            "String",
            BUILT,
            "let e = pick(10).unwrap_err();\n        assert_eq!(e, \"a 10\");",
        ),
        (
            "String",
            BUILT,
            "let e = pick(10).unwrap_err();\n        assert_eq!(e.to_string(), \"a 10\");",
        ),
    ] {
        assert!(exposed(&pick(kind), change, body)?, "{change:?} {body}");
    }
    Ok(())
}

#[test]
fn a_check_that_may_miss_the_changed_error_earns_nothing() -> Result<(), String> {
    for (change, body) in [
        (BUILT, "assert_eq!(pick(1), Ok(1));"),
        (BUILT, "assert!(pick(10).is_err());"),
        (BUILT, "assert_eq!(pick(10).unwrap_err().len(), 4);"),
        (
            BUILT,
            "assert_eq!(pick(10).unwrap_err(), pick(10).unwrap_err());",
        ),
        (BUILT, "assert!(pick(10).unwrap_err().contains(\"10\"));"),
        (BUILT, "assert_ne!(pick(10).unwrap_err(), \"zz\");"),
        (
            BUILT,
            "if false { assert_eq!(pick(10).unwrap_err(), \"a 10\"); }",
        ),
        (OWNED, "assert_eq!(pick(1), Ok(1));"),
        (
            OWNED,
            "assert_eq!(pick(10).unwrap_err().to_uppercase(), \"A\");",
        ),
        // Only the argument changed: this input prints the same.
        (
            ["format!(\"a {n}\")", "format!(\"a {}\", n.max(10))"],
            "assert_eq!(pick(10).unwrap_err(), \"a 10\");",
        ),
    ] {
        assert!(
            !exposed(&pick("String"), change, body)?,
            "{change:?} {body}"
        );
    }
    Ok(())
}

#[test]
fn a_second_source_of_the_error_earns_nothing() -> Result<(), String> {
    let body = "assert_eq!(pick(10).unwrap_err(), \"a\");";
    for owner in [
        "pub fn pick(n: u32) -> Result<u32, String> {\n    if n > 90 {\n        return Err({payload});\n    }\n    if n > 9 {\n        return Err(\"a\".to_string());\n    }\n    Ok(n)\n}\n",
        "pub fn pick(n: u32) -> Result<u32, String> {\n    if n > 90 {\n        return Err({payload});\n    }\n    lower(n)?;\n    Ok(n)\n}\nfn lower(_n: u32) -> Result<(), String> { Err(\"a\".to_string()) }\n",
        "pub fn pick(n: u32) -> Result<u32, String> {\n    if n > 90 {\n        return Err({payload});\n    }\n    lower(n)\n}\nfn lower(_n: u32) -> Result<u32, String> { Err(\"a\".to_string()) }\n",
    ] {
        assert!(!exposed(owner, OWNED, body)?, "{owner}");
    }
    Ok(())
}

#[test]
fn a_converted_error_may_drop_the_text() -> Result<(), String> {
    let owner = "#[derive(Debug, PartialEq)]\npub struct Lost;\nimpl From<String> for Lost { fn from(_: String) -> Lost { Lost } }\npub fn pick(n: u32) -> Result<u32, Lost> {\n    if n > 9 {\n        return Err({payload});\n    }\n    Ok(n)\n}\n";
    let body = "assert_eq!(pick(10).unwrap_err(), Lost);";
    for change in [
        ["format!(\"a {n}\").into()", "format!(\"b {n}\").into()"],
        ["\"a\".to_string().into()", "\"b\".to_string().into()"],
    ] {
        assert!(!exposed(owner, change, body)?, "{change:?}");
    }
    Ok(())
}

/// An `Err` of the file's own may return one error for every payload.
#[test]
fn an_err_function_of_the_file_may_drop_the_payload() -> Result<(), String> {
    let owner = "#[allow(non_snake_case)]\nfn Err(_: u8) -> Result<u32, u8> { Result::Err(7) }\npub fn pick(n: u32) -> Result<u32, u8> {\n    if n > 9 {\n        return Err({payload});\n    }\n    Ok(n)\n}\n";
    for body in [
        "assert_eq!(pick(10), Result::Err(7));",
        "assert_eq!(pick(10).unwrap_err(), 7);",
        "assert_eq!(pick(10).unwrap_err(), 2);",
    ] {
        assert!(!exposed(owner, ["1", "2"], body)?, "{body}");
    }
    Ok(())
}
