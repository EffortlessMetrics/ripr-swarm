//! A public inherent wrapper whose name another inherent method also uses
//! still carries reach when the test's receiver is built as the wrapper's own
//! type (#18017).
//!
//! `Marks::update` is one call to the changed `Marks::adjust_by`. A second
//! workspace function named `update` (`Other::update`) makes the name
//! non-unique, so the name alone is not identity. The test relates only when
//! its receiver is established as a `Marks` (here by a declared type, the
//! binding's or that of the function that builds it); a test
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

const NEW_PREDICATE: &str = "!pick(";

struct TempRepo {
    root: PathBuf,
    changed_line: usize,
}

impl TempRepo {
    fn create(tests: &str) -> Result<Self, String> {
        Self::create_with(&lib_source("!pick(self.0)"), tests)
    }

    fn create_with(lib: &str, tests: &str) -> Result<Self, String> {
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
        let changed_index = lib
            .lines()
            .position(|line| line.contains(NEW_PREDICATE))
            .ok_or("premise: the changed predicate is in lib.rs")?;
        let changed_line = changed_index + 1;
        let new_text = lib.lines().nth(changed_index).unwrap_or_default();
        let old_text = new_text.replace(NEW_PREDICATE, "pick(");
        std::fs::write(root.join("src/lib.rs"), lib)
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
-{old_text}
+{new_text}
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
            if !owner.is_some_and(|owner| {
                owner.ends_with("::adjust_by") || owner.ends_with("::dedup_by")
            }) {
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

fn reach_state(finding: &Finding) -> String {
    format!("{:?}", finding.ripr.reach.state)
}

fn assert_reach_yes(findings: &[Finding]) {
    for finding in findings {
        assert_eq!(reach_state(finding), "Yes", "{finding:?}");
    }
}

fn assert_reach_not_yes(findings: &[Finding]) {
    for finding in findings {
        assert_ne!(reach_state(finding), "Yes", "{finding:?}");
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
    assert_reach_yes(&findings);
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
    assert_reach_not_yes(&findings);
    assert_no_exposed(&findings);
    Ok(())
}

/// #20447: `build` declares that it returns a `Marks`.
#[test]
fn a_receiver_built_by_a_function_that_declares_the_type_reaches_the_changed_method()
-> Result<(), String> {
    for (name, body) in [
        (
            "updates_built",
            "let mut m = build();\n    m.update();\n    assert_eq!(m.0, 4);",
        ),
        (
            "updates_chained",
            "build().update();\n    assert_eq!(build().0, 3);",
        ),
    ] {
        let repo = TempRepo::create(&api_tests(&format!("fn {name}() {{\n    {body}\n}}\n")))?;
        let findings = repo.findings()?;
        assert_eq!(call_related(&findings), [name], "{findings:?}");
        assert_reach_yes(&findings);
        assert_no_exposed(&findings);
    }
    Ok(())
}

#[test]
fn a_receiver_whose_type_is_not_established_is_not_credited_by_name() -> Result<(), String> {
    let repo = TempRepo::create(&api_tests(
        "fn updates_built() {
    let mut m = std::convert::identity(build());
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
    assert_reach_not_yes(&findings);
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
    assert_reach_not_yes(&findings);
    assert_no_exposed(&findings);
    Ok(())
}

const GENERIC_LIB: &str = "pub struct Foo<T>(pub T);

impl Foo<u8> {
    pub fn update(&mut self) {
        self.0 += 1;
    }
}

impl Foo<u16> {
    pub fn adjust_by(&mut self, pick: impl Fn(u16) -> bool) {
        if !pick(self.0) {
            self.0 += 1;
        }
    }

    pub fn update(&mut self) {
        self.adjust_by(|n| n == 3);
    }
}
";

#[test]
fn a_different_generic_specialization_of_the_type_is_not_credited() -> Result<(), String> {
    // `impl_self_type` strips generics, so `Foo<u8>` and `Foo<u16>` share the
    // bare name `Foo`; the test calls the `Foo<u8>` method, not the one whose
    // chain reaches the changed `Foo<u16>::adjust_by`.
    let repo = TempRepo::create_with(
        GENERIC_LIB,
        "use marks::Foo;

#[test]
fn updates_u8() {
    let mut f: Foo<u8> = Foo(1);
    f.update();
    assert_eq!(f.0, 2);
}
",
    )?;
    let findings = repo.findings()?;
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_reach_not_yes(&findings);
    assert_no_exposed(&findings);
    Ok(())
}

const MODULE_LIB: &str = "pub mod a {
    pub struct Marks(pub i32);

    impl Marks {
        pub fn adjust_by(&mut self, pick: impl Fn(i32) -> bool) {
            if !pick(self.0) {
                self.0 += 1;
            }
        }

        pub fn update(&mut self) {
            self.adjust_by(|n| n == 3);
        }
    }
}

pub mod b {
    pub struct Marks(pub i32);

    impl Marks {
        pub fn update(&mut self) {
            self.0 += 1;
        }
    }
}
";

#[test]
fn two_modules_each_defining_the_type_are_not_told_apart_by_name() -> Result<(), String> {
    let repo = TempRepo::create_with(
        MODULE_LIB,
        "use marks::b::Marks;

#[test]
fn updates_b() {
    let mut m: Marks = Marks(3);
    m.update();
    assert_eq!(m.0, 4);
}
",
    )?;
    let findings = repo.findings()?;
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_reach_not_yes(&findings);
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn a_rebound_receiver_name_is_not_credited() -> Result<(), String> {
    let repo = TempRepo::create(&api_tests(
        "fn rebound() {
    let m: Marks = Marks(3);
    let mut m: Other = Other(3);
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
    assert_reach_not_yes(&findings);
    assert_no_exposed(&findings);
    Ok(())
}

/// Acceptance bullet 3 of #18017, smallvec-shaped: `dedup` is one call to the
/// changed `dedup_by`, and another type also has a `dedup`.
const SMALLVEC_LIB: &str = "pub struct SmallVec<T> {
    pub items: Vec<T>,
}

#[macro_export]
macro_rules! smallvec {
    ($($x:expr),* $(,)?) => {
        $crate::SmallVec::from_vec(vec![$($x),*])
    };
}

impl<T: PartialEq> SmallVec<T> {
    pub fn from_vec(items: Vec<T>) -> Self {
        SmallVec { items }
    }

    pub fn dedup_by<F>(&mut self, mut pick: F)
    where
        F: FnMut(&mut T, &mut T) -> bool,
    {
        let mut i = 1;
        while i < self.items.len() {
            let (a, b) = self.items.split_at_mut(i);
            if !pick(&mut b[0], &mut a[i - 1]) {
                i += 1;
            } else {
                self.items.remove(i);
            }
        }
    }

    pub fn dedup(&mut self) {
        self.dedup_by(|a, b| a == b)
    }
}

pub struct Other(pub Vec<i32>);

impl Other {
    pub fn dedup(&mut self) {
        self.0.dedup();
    }
}
";

#[test]
fn a_from_vec_receiver_reaches_a_shared_name_dedup_wrapper() -> Result<(), String> {
    // `SmallVec::from_vec(..)` is a constructor of the wrapper's own type, so
    // the unannotated binding is established as a `SmallVec`.
    let repo = TempRepo::create_with(
        SMALLVEC_LIB,
        "use marks::SmallVec;

#[test]
fn dedups_from_vec() {
    let mut dupes = SmallVec::from_vec(vec![1, 1, 2]);
    dupes.dedup();
    assert_eq!(dupes.items, vec![1, 2]);
}
",
    )?;
    let findings = repo.findings()?;
    assert_eq!(call_related(&findings), ["dedups_from_vec"], "{findings:?}");
    assert_reach_yes(&findings);
    assert_no_exposed(&findings);
    Ok(())
}

#[test]
fn a_macro_built_receiver_is_not_delivered_for_a_shared_name_wrapper() -> Result<(), String> {
    // Not delivered: the receiver type of `smallvec![..]` is not read through
    // the macro body, so the test stays unrelated (fail closed).
    let repo = TempRepo::create_with(
        SMALLVEC_LIB,
        "use marks::smallvec;

#[test]
fn dedups_macro() {
    let mut dupes = smallvec![1, 1, 2];
    dupes.dedup();
    assert_eq!(dupes.items, vec![1, 2]);
}
",
    )?;
    let findings = repo.findings()?;
    assert_eq!(
        call_related(&findings),
        Vec::<String>::new(),
        "{findings:?}"
    );
    assert_reach_not_yes(&findings);
    assert_no_exposed(&findings);
    Ok(())
}

fn assert_unrelated(findings: &[Finding]) {
    assert_eq!(call_related(findings), Vec::<String>::new(), "{findings:?}");
    assert_reach_not_yes(findings);
    assert_no_exposed(findings);
}

const MARKS_TEST: &str = "fn updates_marks() {
    let mut m: Marks = Marks(3);
    m.update();
    assert_eq!(m.0, 4);
}
";

fn trait_tests() -> String {
    format!("use marks::Touch;\n{}", api_tests(MARKS_TEST))
}

#[test]
fn a_same_named_trait_impl_on_the_type_fails_closed() -> Result<(), String> {
    // With `Touch` in scope, `m.update()` resolves to `<Marks as Touch>::update`
    // (the `&self` probe step comes before `&mut self`), so the declared type
    // is not identity.
    let lib = format!(
        "{}\npub trait Touch {{\n    fn update(&self);\n}}\n\nimpl Touch for Marks {{\n    fn update(&self) {{}}\n}}\n",
        lib_source("!pick(self.0)")
    );
    let repo = TempRepo::create_with(&lib, &trait_tests())?;
    assert_unrelated(&repo.findings()?);
    Ok(())
}

#[test]
fn a_same_named_trait_default_method_fails_closed() -> Result<(), String> {
    let lib = format!(
        "{}\npub trait Touch {{\n    fn update(&self) {{}}\n}}\n\nimpl Touch for Marks {{}}\n",
        lib_source("!pick(self.0)")
    );
    let repo = TempRepo::create_with(&lib, &trait_tests())?;
    assert_unrelated(&repo.findings()?);
    Ok(())
}

#[test]
fn a_field_receiver_is_not_credited_by_name() -> Result<(), String> {
    let repo = TempRepo::create(&format!(
        "use marks::{{Marks, Other, build}};\n\nstruct Holder {{\n    inner: Marks,\n}}\n\n#[test]\n{}",
        "fn updates_field() {
    let mut h = Holder { inner: Marks(3) };
    h.inner.update();
    assert_eq!(h.inner.0, 4);
}
"
    ))?;
    assert_unrelated(&repo.findings()?);
    Ok(())
}

#[test]
fn a_chained_call_on_a_builder_result_is_not_credited_by_name() -> Result<(), String> {
    let repo = TempRepo::create(&api_tests(
        "fn updates_chained() {
    std::convert::identity(build()).update();
    assert_eq!(build().0, 3);
}
",
    ))?;
    assert_unrelated(&repo.findings()?);
    Ok(())
}

#[test]
fn a_path_call_of_the_wrapper_is_not_credited_by_name() -> Result<(), String> {
    let repo = TempRepo::create(&api_tests(
        "fn updates_by_path() {
    let mut m: Marks = Marks(3);
    Marks::update(&mut m);
    assert_eq!(m.0, 4);
}
",
    ))?;
    assert_unrelated(&repo.findings()?);
    Ok(())
}
