#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::facts"))]
use super::super::build_index;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_dir(name: &str) -> Result<TempDir, Box<dyn Error>> {
    let stamp = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-{name}-{stamp}"));
    fs::create_dir_all(&root)?;
    Ok(TempDir(root))
}

#[test]
fn macro_generated_tests_are_indexed_at_their_invocations() -> Result<(), Box<dyn Error>> {
    let dir = temp_dir("macro-generated-tests")?;
    let root = dir.0.as_path();
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("tests"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"macrocase\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n",
    )?;
    fs::write(
        root.join("tests/gen.rs"),
        "macro_rules! age_case {\n    ($name:ident, $age:expr, $want:expr) => {\n        #[test]\n        fn $name() {\n            assert_eq!(macrocase::is_adult($age), $want);\n        }\n    };\n}\n\nage_case!(seventeen_is_minor, 17, false);\nage_case!(eighteen_is_adult, 18, true);\n",
    )?;
    let index = build_index(
        root,
        &[PathBuf::from("src/lib.rs"), PathBuf::from("tests/gen.rs")],
    )?;
    let tests: Vec<_> = index
        .tests()
        .iter()
        .map(|test| {
            (
                test.name.clone(),
                test.start_line,
                test.calls.iter().any(|call| call.name == "is_adult"),
                test.assertions.len(),
            )
        })
        .collect();
    assert_eq!(
        tests,
        vec![
            ("seventeen_is_minor".to_string(), 10, true, 1),
            ("eighteen_is_adult".to_string(), 11, true, 1),
        ]
    );
    Ok(())
}

type IndexedTest = (String, usize, bool, usize);

fn indexed_tests(name: &str, test_file: &str) -> Result<Vec<IndexedTest>, Box<dyn Error>> {
    let dir = temp_dir(name)?;
    let root = dir.0.as_path();
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("tests"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"macrocase\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n",
    )?;
    fs::write(root.join("tests/gen.rs"), test_file)?;
    let index = build_index(
        root,
        &[PathBuf::from("src/lib.rs"), PathBuf::from("tests/gen.rs")],
    )?;
    Ok(index
        .tests()
        .iter()
        .map(|test| {
            (
                test.name.clone(),
                test.start_line,
                test.calls.iter().any(|call| call.name == "is_adult"),
                test.assertions.len(),
            )
        })
        .collect())
}

#[test]
fn literal_tests_in_an_identity_macro_are_indexed_at_the_invocation() -> Result<(), Box<dyn Error>>
{
    let identity = "macro_rules! suite {\n    ($($t:tt)*) => { $($t)* };\n}\n\nsuite! {\n    #[test]\n    fn adult() {\n        assert!(macrocase::is_adult(18));\n    }\n\n    #[test]\n    fn minor() {\n        assert!(!macrocase::is_adult(17));\n    }\n}\n";
    assert_eq!(
        indexed_tests("identity-macro-tests", identity)?,
        vec![
            ("adult".to_string(), 5, true, 1),
            ("minor".to_string(), 5, true, 1),
        ]
    );
    // Negative control: the same literal tokens inside a macro that is
    // not the identity (it gates them) register nothing.
    let gating = identity.replace(
        "{ $($t)* }",
        "{ #[cfg(feature = \"slow\")] mod gated { $($t)* } }",
    );
    assert_ne!(gating, identity);
    assert!(indexed_tests("gating-macro-tests", &gating)?.is_empty());
    // And no double registration alongside an ordinary test.
    let mixed =
        format!("{identity}\n#[test]\nfn plain() {{\n    assert!(macrocase::is_adult(30));\n}}\n");
    let mut names: Vec<_> = indexed_tests("mixed-macro-tests", &mixed)?
        .into_iter()
        .map(|test| test.0)
        .collect();
    names.sort();
    assert_eq!(names, vec!["adult", "minor", "plain"]);
    Ok(())
}

/// Resolving each file's imported macro definitions re-parses it, so the
/// registration loop must observe the run's token (#1604). A token whose
/// budget is already spent has to abort it and leave the index unchanged
/// (the test count must not grow). One file and an already-spent budget do not pin where
/// in the loop the checkpoint sits.
#[test]
fn registration_observes_an_expired_budget_per_file() -> Result<(), Box<dyn Error>> {
    use crate::analysis::cancellation::{AnalysisCancellationToken, with_token};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let dir = temp_dir("macro-generated-cancel")?;
    let root = dir.0.as_path();
    fs::create_dir_all(root.join("tests"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"macrocancel\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    fs::write(
        root.join("tests/gen.rs"),
        "macro_rules! case {\n    ($name:ident) => {\n        #[test]\n        fn $name() {}\n    };\n}\n\ncase!(generated);\n",
    )?;
    let mut index = build_index(root, &[PathBuf::from("tests/gen.rs")])?;
    let before = index.tests().len();

    let started = Instant::now();
    let token = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_millis(1),
        Arc::new(move || started + Duration::from_millis(1)),
    );
    let result = with_token(&token, || super::register_macro_generated_tests(&mut index));
    assert_eq!(
        result.err().as_deref(),
        Some("analysis cancelled: DeadlineExceeded")
    );
    assert_eq!(index.tests().len(), before);
    Ok(())
}
