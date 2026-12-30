#![cfg(feature = "lang-rust")]
#![cfg(not(ripr_lib_test_skip = "analysis::classify"))]

//! #21935: trailing list comments and unrelated `std::assert_eq!` must not
//! drop exact credit from an otherwise exposed finding.

use crate::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Repo {
    root: PathBuf,
}

impl Repo {
    fn create(lib_and_test: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-issue-21935-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = Self { root };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            repo.root.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("src/lib.rs"), lib_and_test).map_err(|e| e.to_string())?;
        std::fs::write(repo.root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
        Ok(repo)
    }

    fn classes_on_line(
        &self,
        family: ProbeFamily,
        line: usize,
    ) -> Result<Vec<ExposureClass>, String> {
        let report = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(report
            .findings
            .iter()
            .filter(|finding| finding.probe.family == family && finding.probe.location.line == line)
            .map(|finding| finding.class.clone())
            .collect())
    }

    fn all_exposed_on_line(&self, family: ProbeFamily, line: usize) -> Result<(), String> {
        let report = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let findings: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.probe.family == family && finding.probe.location.line == line)
            .collect();
        assert!(
            !findings.is_empty(),
            "no {family:?} findings on line {line}"
        );
        for finding in &findings {
            assert_eq!(
                finding.class,
                ExposureClass::Exposed,
                "probe={:?} propagate={:?} observe={:?} discriminate={:?}",
                finding.probe.expression,
                finding.ripr.propagate.state,
                finding.ripr.reveal.observe.state,
                finding.ripr.reveal.discriminate.state,
            );
        }
        Ok(())
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const LIST_BODY: &str = "pub fn f(path: &str) -> Vec<String> {\n    vec![\n        \"--quiet\".to_string(),\n        \"--depth=2\".to_string(), // shallow\n        path.to_string(),\n    ]\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        assert_eq!(f(\"x\"), vec![\"--quiet\", \"--depth=2\", \"x\"]);\n    }\n}\n";

const LIST_PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,3 +3,3 @@\n         \"--quiet\".to_string(),\n-        \"--depth=1\".to_string(), // shallow\n+        \"--depth=2\".to_string(), // shallow\n         path.to_string(),\n";

const MATCH_BODY: &str = "pub fn f(x: i32) -> i32 {\n    match x {\n        7 => 9,\n        _ => 0,\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        assert_eq!(f(7), 9);\n        std::assert_eq!(1, 1);\n    }\n}\n";

const MATCH_PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,3 +2,3 @@\n     match x {\n-        7 => 8,\n+        7 => 9,\n         _ => 0,\n";

#[test]
fn trailing_comment_on_a_changed_vec_entry_stays_exposed() -> Result<(), String> {
    let repo = Repo::create(LIST_BODY, LIST_PATCH)?;
    repo.all_exposed_on_line(ProbeFamily::ReturnValue, 4)
}

#[test]
fn unrelated_std_assert_eq_after_glob_import_keeps_match_arm_exposed() -> Result<(), String> {
    let repo = Repo::create(MATCH_BODY, MATCH_PATCH)?;
    repo.all_exposed_on_line(ProbeFamily::MatchArm, 3)
}

#[test]
fn same_line_std_assert_eq_before_glob_import_assert_eq_stays_fail_closed() -> Result<(), String> {
    let body = "pub fn f(x: i32) -> i32 {\n    match x {\n        7 => 9,\n        _ => 0,\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        std::assert_eq!(1, 1); assert_eq!(f(7), 9);\n    }\n}\n";
    let repo = Repo::create(body, MATCH_PATCH)?;
    let classes = repo.classes_on_line(ProbeFamily::MatchArm, 3)?;
    assert!(
        classes.iter().all(|class| *class != ExposureClass::Exposed),
        "{classes:?}"
    );
    Ok(())
}

#[test]
fn foreign_assert_eq_macro_stays_fail_closed() -> Result<(), String> {
    let body = "pub fn f(x: i32) -> i32 {\n    match x {\n        7 => 9,\n        _ => 0,\n    }\n}\n\n#[macro_export]\nmacro_rules! foreign_assert_eq {\n    ($a:expr, $b:expr) => {\n        if $a != $b {\n            panic!(\"foreign\");\n        }\n    };\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn pins() {\n        foreign_assert_eq!(f(7), 9);\n    }\n}\n";
    let repo = Repo::create(body, MATCH_PATCH)?;
    let classes = repo.classes_on_line(ProbeFamily::MatchArm, 3)?;
    assert!(
        classes.iter().all(|class| *class != ExposureClass::Exposed),
        "{classes:?}"
    );
    Ok(())
}
