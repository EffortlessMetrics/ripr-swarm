#![cfg(not(ripr_lib_test_skip = "app::review_config_scope::tests"))]

use super::{
    DiffScopedReviewExclusions, diff_scoped_review_exclusions, path_excluded_from_review_judgment,
};
use crate::analysis::parse_unified_diff_with_metadata;
use crate::config::{RiprConfig, RustLanguageConfig};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl TempRepo {
    fn create(attributes: &str, extra_file: Option<&str>) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let repo = Self {
            root: std::env::temp_dir().join(format!(
                "ripr-review-config-scope-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            )),
        };
        std::fs::create_dir_all(repo.root.join("src")).map_err(|error| error.to_string())?;
        repo.write(
            "Cargo.toml",
            "[package]\nname = \"review-scope\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )?;
        repo.write(
            "src/lib.rs",
            "pub fn boundary(n: u32) -> bool {\n    n > 10\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(boundary(50));\n    }\n}\n",
        )?;
        if let Some(path) = extra_file {
            repo.write(path, "pub fn helper() -> u32 { 1 }\n")?;
        }
        repo.write(".gitattributes", attributes)?;
        git(&repo.root, &["init", "-q"])?;
        git(&repo.root, &["config", "core.autocrlf", "false"])?;
        git(&repo.root, &["add", "."])?;
        git(&repo.root, &["commit", "-q", "-m", "base"])?;
        repo.write(
            "src/lib.rs",
            "pub fn boundary(n: u32) -> bool {\n    n >= 10\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn weak() {\n        assert!(boundary(50));\n    }\n}\n",
        )?;
        if let Some(path) = extra_file {
            repo.write(path, "pub fn helper() -> u32 { 2 }\n")?;
        }
        git(&repo.root, &["commit", "-q", "-a", "-m", "change"])?;
        Ok(repo)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let full = self.root.join(path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(full, text).map_err(|error| error.to_string())
    }

    fn diff_text(&self) -> Result<String, String> {
        crate::git::run_git_output_with_deadline(&self.root, &["diff", "HEAD~1...HEAD"], None)
            .map_err(|error| error.to_string())
            .and_then(|output| {
                if output.status.success() {
                    String::from_utf8(output.stdout).map_err(|error| error.to_string())
                } else {
                    Err("git diff failed".to_string())
                }
            })
    }
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let mut full = vec![
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
    ];
    full.extend_from_slice(args);
    crate::testing::fixture_git::fixture_git_ok(root, &full)
}

fn exclusions_for(
    repo: &TempRepo,
    config: &RiprConfig,
) -> Result<DiffScopedReviewExclusions, String> {
    let diff_text = repo.diff_text()?;
    let diff = parse_unified_diff_with_metadata(&diff_text);
    diff_scoped_review_exclusions(&repo.root, config, &diff, "HEAD~1", "HEAD", true, None)
}

#[test]
fn linguist_generated_lib_rs_is_excluded_from_review_judgment() -> Result<(), String> {
    let repo = TempRepo::create("src/lib.rs linguist-generated\n", None)?;
    let config = RiprConfig::default();
    let exclusions = exclusions_for(&repo, &config)?;
    assert!(exclusions.scope.gitattributes_excluded_files == ["src/lib.rs"]);
    assert!(path_excluded_from_review_judgment(
        Path::new("src/lib.rs"),
        &exclusions.judgment_excluded_paths
    ));
    Ok(())
}

#[test]
fn an_ordinary_changed_file_stays_in_the_review_judgment_set() -> Result<(), String> {
    let repo = TempRepo::create("src/extra.rs linguist-generated\n", Some("src/extra.rs"))?;
    let config = RiprConfig::default();
    let exclusions = exclusions_for(&repo, &config)?;
    assert!(exclusions.scope.gitattributes_excluded_files == ["src/extra.rs"]);
    assert!(!path_excluded_from_review_judgment(
        Path::new("src/lib.rs"),
        &exclusions.judgment_excluded_paths
    ));
    Ok(())
}

#[test]
fn linguist_negation_overrides_an_earlier_glob() -> Result<(), String> {
    let repo = TempRepo::create(
        "src/*.rs linguist-generated\nsrc/lib.rs -linguist-generated\n",
        None,
    )?;
    let config = RiprConfig::default();
    let exclusions = exclusions_for(&repo, &config)?;
    assert!(exclusions.scope.gitattributes_excluded_files.is_empty());
    assert!(!path_excluded_from_review_judgment(
        Path::new("src/lib.rs"),
        &exclusions.judgment_excluded_paths
    ));
    Ok(())
}

#[test]
fn generated_file_patterns_compose_with_gitattributes_exclusions() -> Result<(), String> {
    let repo = TempRepo::create("src/extra.rs linguist-generated\n", Some("src/extra.rs"))?;
    let mut config = RiprConfig::default();
    config.languages.rust = RustLanguageConfig {
        generated_file_patterns: vec!["src/lib.rs".into()],
        ..RustLanguageConfig::default()
    };
    let exclusions = exclusions_for(&repo, &config)?;
    assert_eq!(
        exclusions.scope.excluded_files,
        vec!["src/lib.rs".to_string()]
    );
    assert_eq!(
        exclusions.scope.gitattributes_excluded_files,
        vec!["src/extra.rs".to_string()]
    );
    for path in ["src/lib.rs", "src/extra.rs"] {
        assert!(path_excluded_from_review_judgment(
            Path::new(path),
            &exclusions.judgment_excluded_paths
        ));
    }
    Ok(())
}

#[test]
fn gitattributes_exclusions_surface_in_review_scope() -> Result<(), String> {
    let repo = TempRepo::create("src/lib.rs linguist-generated\n", None)?;
    let exclusions = exclusions_for(&repo, &RiprConfig::default())?;
    assert_eq!(
        exclusions.scope.gitattributes_excluded_files,
        vec!["src/lib.rs".to_string()]
    );
    Ok(())
}
