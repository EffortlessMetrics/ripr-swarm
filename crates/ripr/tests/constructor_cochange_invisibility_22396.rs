//! #22396: a method line stays not `exposed` when the same diff changes the
//! constructor that built the tested receiver and the two edits cancel at the
//! asserted input.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"cochange\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

const LIB: &str = "use std::str::FromStr;\n\npub struct Size(u32);\n\npub mod demo {\n    pub use super::Size;\n}\n\nimpl Size {\n    pub fn new(n: u32) -> Self {\n        Self(n * 4)\n    }\n\n    pub fn parse(s: &str) -> Result<Self, ()> {\n        Self::from_str(s)\n    }\n\n    pub fn size(&self) -> u32 {\n        self.0 * 10\n    }\n}\n\nimpl FromStr for Size {\n    type Err = ();\n    fn from_str(s: &str) -> Result<Self, Self::Err> {\n        match s {\n            \"m\" => Ok(Self(4)),\n            _ => Err(()),\n        }\n    }\n}\n";

const LIB_STR_PARSE: &str = "use std::str::FromStr;\n\npub enum Bad {}\n\npub struct Size(u32);\n\npub mod demo {\n    pub use super::Size;\n}\n\nimpl Size {\n    pub fn new(n: u32) -> Self {\n        Self(n * 4)\n    }\n\n    pub fn parse(s: &str) -> Result<Self, Bad> {\n        s.parse()\n    }\n\n    pub fn size(&self) -> u32 {\n        self.0 * 10\n    }\n}\n\nimpl FromStr for Size {\n    type Err = ();\n    fn from_str(s: &str) -> Result<Self, Self::Err> {\n        match s {\n            \"m\" => Ok(Self(4)),\n            _ => Err(()),\n        }\n    }\n}\n";

/// One unified hunk over the whole file, mapping each 1-based `line` from `old`
/// text to the corresponding line in `new_source`.
fn whole_file_diff(path: &str, new_source: &str, edits: &[(usize, &str)]) -> String {
    let lines: Vec<&str> = new_source.lines().collect();
    let mut body = String::new();
    for (index, line) in lines.iter().enumerate() {
        let line_no = index + 1;
        if let Some((_, old)) = edits.iter().find(|(number, _)| *number == line_no) {
            body.push_str(&format!("-{old}\n+{line}\n"));
        } else {
            body.push_str(&format!(" {line}\n"));
        }
    }
    format!(
        "diff --git a/{path} b/{path}\nindex 0000000..1111111 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,{count} +1,{count} @@\n{body}",
        count = lines.len()
    )
}

fn from_str_cochange_diff(new_source: &str) -> String {
    whole_file_diff(
        "src/lib.rs",
        new_source,
        &[
            (19, "        self.0 * 20"),
            (27, "            \"m\" => Ok(Self(2)),"),
        ],
    )
}

fn from_str_cochange_diff_str_parse(new_source: &str) -> String {
    whole_file_diff(
        "src/lib.rs",
        new_source,
        &[
            (21, "        self.0 * 20"),
            (29, "            \"m\" => Ok(Self(2)),"),
        ],
    )
}

fn new_cochange_diff(new_source: &str) -> String {
    whole_file_diff(
        "src/lib.rs",
        new_source,
        &[(11, "        Self(n * 2)"), (19, "        self.0 * 20")],
    )
}

fn size_only_diff(new_source: &str) -> String {
    whole_file_diff("src/lib.rs", new_source, &[(19, "        self.0 * 20")])
}

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn size_finding_embedded(lib_with_test: &str, diff: &str) -> Result<ripr::Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-constructor-cochange-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write("Cargo.toml", MANIFEST)?;
    write("src/lib.rs", lib_with_test)?;
    write("diff.patch", diff)?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    size_finding_from_output(output.findings)
}

fn size_finding_from_output(findings: Vec<ripr::Finding>) -> Result<ripr::Finding, String> {
    findings
        .into_iter()
        .find(|finding| {
            finding.probe.expression == "self.0 * 10"
                || finding.probe.before.as_deref() == Some("self.0 * 20")
        })
        .ok_or_else(|| "no size finding".to_string())
}

fn size_finding(lib: &str, diff: &str, test: &str) -> Result<ripr::Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-constructor-cochange-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| format!("tests dir: {error}"))?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write("Cargo.toml", MANIFEST)?;
    write("src/lib.rs", lib)?;
    write("tests/it.rs", test)?;
    write("diff.patch", diff)?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    size_finding_from_output(output.findings)
}

fn infect_withholds_exposure(finding: &ripr::Finding) -> bool {
    finding
        .ripr
        .infect
        .summary
        .contains("evaluate to the same value")
}

#[test]
fn a_co_changed_from_str_parse_receiver_hides_the_changed_size_line_in_assert_eq()
-> Result<(), String> {
    let test = "use cochange::Size;\n\n#[test]\nfn pinned() {\n    assert_eq!(Size::parse(\"m\").unwrap().size(), 40);\n}\n";
    let finding = size_finding(LIB, &from_str_cochange_diff(LIB), test)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(
        infect_withholds_exposure(&finding),
        "{:?}",
        finding.ripr.infect
    );
    Ok(())
}

#[test]
fn a_co_changed_from_str_parse_receiver_hides_the_changed_size_line_in_a_local_binding()
-> Result<(), String> {
    let lib = format!(
        "{LIB}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn pinned() {{\n        let v = Size::parse(\"m\").unwrap();\n        assert_eq!(v.size(), 40);\n    }}\n}}\n"
    );
    let finding = size_finding_embedded(&lib, &from_str_cochange_diff(&lib))?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(infect_withholds_exposure(&finding));
    Ok(())
}

#[test]
fn a_co_changed_from_str_parse_receiver_hides_the_changed_size_line_on_a_qualified_path()
-> Result<(), String> {
    let test = "use cochange::demo;\n\n#[test]\nfn pinned() {\n    assert_eq!(demo::Size::parse(\"m\").unwrap().size(), 40);\n}\n";
    let finding = size_finding(LIB, &from_str_cochange_diff(LIB), test)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(infect_withholds_exposure(&finding));
    Ok(())
}

#[test]
fn a_co_changed_str_parse_receiver_hides_the_changed_size_line() -> Result<(), String> {
    let test = "use cochange::Size;\n\n#[test]\nfn pinned() {\n    assert_eq!(Size::parse(\"m\").unwrap().size(), 40);\n}\n";
    let finding = size_finding(
        LIB_STR_PARSE,
        &from_str_cochange_diff_str_parse(LIB_STR_PARSE),
        test,
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(infect_withholds_exposure(&finding));
    Ok(())
}

#[test]
fn a_co_changed_new_receiver_hides_the_changed_size_line() -> Result<(), String> {
    let test = "use cochange::Size;\n\n#[test]\nfn pinned() {\n    assert_eq!(Size::new(1).size(), 40);\n}\n";
    let finding = size_finding(LIB, &new_cochange_diff(LIB), test)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(infect_withholds_exposure(&finding));
    Ok(())
}

#[test]
fn a_newly_ok_from_str_arm_with_co_changed_size_stays_exposed() -> Result<(), String> {
    const LIB_WITH_X_ARM: &str = "use std::str::FromStr;\n\npub struct Size(u32);\n\npub mod demo {\n    pub use super::Size;\n}\n\nimpl Size {\n    pub fn new(n: u32) -> Self {\n        Self(n * 4)\n    }\n\n    pub fn parse(s: &str) -> Result<Self, ()> {\n        Self::from_str(s)\n    }\n\n    pub fn size(&self) -> u32 {\n        self.0 * 10\n    }\n}\n\nimpl FromStr for Size {\n    type Err = ();\n    fn from_str(s: &str) -> Result<Self, Self::Err> {\n        match s {\n            \"m\" => Ok(Self(4)),\n            \"x\" => Ok(Self(1)),\n            _ => Err(()),\n        }\n    }\n}\n";
    let test = "use cochange::Size;\n\n#[test]\nfn pinned() {\n    assert_eq!(Size::parse(\"m\").unwrap().size(), 40);\n}\n";
    let diff = whole_file_diff(
        "src/lib.rs",
        LIB_WITH_X_ARM,
        &[
            (19, "        self.0 * 20"),
            (27, "            \"m\" => Err(()),"),
        ],
    );
    let finding = size_finding(LIB_WITH_X_ARM, &diff, test)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn only_the_size_line_changes_the_constructor_stays_exposed() -> Result<(), String> {
    let test = "use cochange::Size;\n\n#[test]\nfn pinned() {\n    assert_eq!(Size::parse(\"m\").unwrap().size(), 40);\n}\n";
    let finding = size_finding(LIB, &size_only_diff(LIB), test)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_receiver_changed_after_its_let_is_not_read_as_its_initializer() -> Result<(), String> {
    let lib = LIB.to_string()
        + "\nimpl Size {\n    pub fn grow(&mut self) {\n        self.0 += 1;\n    }\n}\n";
    // The old crate gives 3 * 20 = 60 here, the new one 5 * 10 = 50.
    let test = "use cochange::Size;\n\n#[test]\nfn pinned() {\n    let mut v = Size::parse(\"m\").unwrap();\n    v.grow();\n    assert_eq!(v.size(), 50);\n}\n";
    let finding = size_finding(&lib, &from_str_cochange_diff(&lib), test)?;
    assert!(
        !infect_withholds_exposure(&finding),
        "{:?}",
        finding.ripr.infect
    );
    Ok(())
}
