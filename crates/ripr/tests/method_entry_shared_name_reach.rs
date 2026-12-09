//! A public inherent wrapper whose name another inherent method also uses
//! still carries reach when the test's receiver is built as the wrapper's own
//! type (#18017).
//!
//! `Marks::update` is one call to the changed `Marks::adjust_by`. A second
//! workspace function named `update` (`Other::update`) makes the name
//! non-unique, so the name alone is not identity. The test relates only when
//! its receiver is established as a `Marks` (here by a declared type); a test
//! that calls only `Other::update`, or whose receiver type is not established,
//! stays unrelated. The reach never raises the class to `exposed` by itself.

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

fn lib_source(predicate: &str) -> String {
    format!(
        "pub struct Marks(pub i32);

impl Marks {{
    pub fn adjust_by(&mut self, pick: impl Fn(i32) -> bool) {{
        if {predicate} {{
            self.0 += 1;
        }}
    }}

    pub fn update(&mut self) {{
        self.adjust_by(|n| n == 3);
    }}
}}

pub struct Other(pub i32);

impl Other {{
    pub fn update(&mut self) {{
        self.0 += 1;
    }}
}}

pub fn build() -> Marks {{
    Marks(3)
}}
"
    )
}

const OLD_PREDICATE: &str = "pick(self.0)";
const NEW_PREDICATE: &str = "!pick(self.0)";

struct TempRepo {
    root: PathBuf,
    changed_line: usize,
}

impl TempRepo {
    fn create(tests: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-method-entry-shared-name-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create tests directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"marks\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        let lib = lib_source(NEW_PREDICATE);
        let changed_line = lib
            .lines()
            .position(|line| line.contains(NEW_PREDICATE))
            .map(|index| index + 1)
            .ok_or("premise: the changed predicate is in lib.rs")?;
        std::fs::write(root.join("src/lib.rs"), &lib)
            .map_err(|error| format!("write lib.rs failed: {error}"))?;
        std::fs::write(root.join("tests/api.rs"), tests)
            .map_err(|error| format!("write api.rs failed: {error}"))?;
        std::fs::write(
            root.join("diff.patch"),
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{changed_line},1 +{changed_line},1 @@
-        if {OLD_PREDICATE} {{
+        if {NEW_PREDICATE} {{
"
            ),
        )
        .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root, changed_line })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let findings: Vec<Finding> = output
            .findings
            .into_iter()
            .filter(|finding| finding.probe.location.line == self.changed_line)
            .collect();
        if findings.is_empty() {
            return Err("premise: the changed line yields a finding".to_string());
        }
        for finding in &findings {
            let owner = finding.probe.owner.as_ref().map(|owner| owner.0.as_str());
            if !owner.is_some_and(|owner| owner.ends_with("::adjust_by")) {
                return Err(format!(
                    "premise: the finding is owned by adjust_by: {finding:?}"
                ));
            }
        }
        Ok(findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn call_related(findings: &[Finding]) -> Vec<String> {
    let mut names: Vec<String> = findings
        .iter()
        .flat_map(|finding| &finding.related_tests)
        .filter(|test| {
            matches!(
                test.relation_reason,
                Some(RelationReason::HelperOwnerCall | RelationReason::DirectOwnerCall)
            )
        })
        .map(|test| test.name.clone())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn api_tests(body: &str) -> String {
    format!("use marks::{{Marks, Other, build}};\n\n#[test]\n{body}")
}

fn assert_no_exposed(findings: &[Finding]) {
    for finding in findings {
        assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    }
}

#[test]
fn a_declared_marks_receiver_reaches_the_changed_method_despite_a_same_named_method()
-> Result<(), String> {
    let repo = TempRepo::create(&api_tests(
        "fn updates_marks() {
    let mut m: Marks = Marks(3);
    m.update();
    assert_eq!(m.0, 4);
}
",
    ))?;
    let findings = repo.findings()?;
    assert_eq!(call_related(&findings), ["updates_marks"], "{findings:?}");
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn a_test_calling_only_the_other_type_stays_unrelated() -> Result<(), String> {
    let repo = TempRepo::create(&api_tests(
        "fn updates_other() {
    let mut o: Other = Other(3);
    o.update();
    assert_eq!(o.0, 4);
}
",
    ))?;
    let findings = repo.findings()?;
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn a_receiver_whose_type_is_not_established_is_not_credited_by_name() -> Result<(), String> {
    let repo = TempRepo::create(&api_tests(
        "fn updates_built() {
    let mut m = build();
    m.update();
    assert_eq!(m.0, 4);
}
",
    ))?;
    let findings = repo.findings()?;
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn a_line_calling_both_types_fails_closed() -> Result<(), String> {
    let repo = TempRepo::create(&api_tests(
        "fn mixed() {
    let mut m: Marks = Marks(3);
    let mut o: Other = Other(3);
    o.update(); m.update();
    assert_eq!(o.0, 4);
}
",
    ))?;
    let findings = repo.findings()?;
    // Every receiver on the call line must be a `Marks`; the `Other` one makes
    // the line ambiguous, so it is not credited.
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_no_exposed(&findings);
    Ok(())
}
