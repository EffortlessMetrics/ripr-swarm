#![cfg(not(ripr_lib_test_skip = "analysis::workspace"))]
use super::*;
use crate::analysis::workspace::path_dependencies::enclosed_root_limitation;
use crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS;
use crate::testing::fixture_git::fixture_git_ok;

const PACKAGE: &str = "[package]\nname = \"fees\"\nversion = \"0.1.0\"\n";

/// A temporary tree, removed on drop.
struct Fixture(PathBuf);

impl Fixture {
    fn new(label: &str, files: &[(&str, &str)]) -> Result<Self, String> {
        Self::under(&std::env::temp_dir(), label, files)
    }

    fn under(base: &Path, label: &str, files: &[(&str, &str)]) -> Result<Self, String> {
        let dir = base.join(format!(
            "ripr-enclosing-{label}-{}",
            crate::testing::unique_temp_suffix()
        ));
        std::fs::create_dir(&dir).map_err(|error| error.to_string())?;
        let fixture = Self(std::fs::canonicalize(&dir).map_err(|error| error.to_string())?);
        for (file, text) in files {
            let path = fixture.0.join(file);
            let parent = path.parent().ok_or("fixture file has no parent")?;
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            std::fs::write(path, text).map_err(|error| error.to_string())?;
        }
        Ok(fixture)
    }

    fn repository(label: &str, files: &[(&str, &str)]) -> Result<Self, String> {
        let fixture = Self::new(label, files)?;
        fixture_git_ok(&fixture.0, &["init", "-b", "main"])?;
        Ok(fixture)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn found(package_root: &Path, analysis_root: &Path) -> Option<EnclosingCargoPackage> {
    Some(EnclosingCargoPackage {
        package_root: package_root.to_path_buf(),
        analysis_root: analysis_root.to_path_buf(),
    })
}

#[test]
fn a_git_file_bounds_the_walk_like_a_git_directory() -> Result<(), String> {
    let outer = Fixture::new(
        "git-file",
        &[("repo/Cargo.toml", PACKAGE), ("repo/src/lib.rs", "")],
    )?;
    let repo = outer.0.join("repo");
    fixture_git_ok(
        &repo,
        &[
            "init",
            "-b",
            "main",
            "--separate-git-dir",
            "../separate.git",
        ],
    )?;
    assert!(repo.join(".git").is_file(), "fixture must use a Git file");
    assert_eq!(
        enclosing_cargo_package(&repo.join("src")),
        found(&repo, &repo)
    );
    Ok(())
}

#[test]
fn nothing_is_adopted_without_a_git_marker() -> Result<(), String> {
    // Beside the checkout: a `TMPDIR` under `target` sits inside its `.git`.
    let beside = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .ok_or("the checkout has no parent directory")?;
    let tree = Fixture::under(
        beside,
        "no-git",
        &[("Cargo.toml", PACKAGE), ("src/lib.rs", "")],
    )?;
    assert_eq!(enclosing_cargo_package(&tree.0.join("src")), None);
    Ok(())
}

#[test]
fn a_root_with_a_manifest_at_or_below_it_is_not_enclosed() -> Result<(), String> {
    let repo = Fixture::repository(
        "below",
        &[
            ("Cargo.toml", PACKAGE),
            ("tools/helper/Cargo.toml", PACKAGE),
        ],
    )?;
    assert_eq!(enclosing_cargo_package(&repo.0), None);
    assert_eq!(enclosing_cargo_package(&repo.0.join("tools")), None);
    Ok(())
}

#[test]
fn standalone_and_excluded_packages_name_what_plain_check_resolves() -> Result<(), String> {
    let standalone = format!("{PACKAGE}[workspace]\n");
    let repo = Fixture::repository(
        "standalone",
        &[
            ("Cargo.toml", "[workspace]\nexclude = [\"excluded\"]\n"),
            ("excluded/Cargo.toml", PACKAGE),
            ("excluded/src/lib.rs", ""),
            ("standalone/Cargo.toml", &standalone),
            ("standalone/src/lib.rs", ""),
        ],
    )?;
    let excluded = repo.0.join("excluded");
    assert_eq!(
        enclosing_cargo_package(&excluded.join("src")),
        found(&excluded, &repo.0)
    );
    let standalone = repo.0.join("standalone");
    assert_eq!(
        enclosing_cargo_package(&standalone.join("src")),
        found(&standalone, &standalone)
    );
    Ok(())
}

#[test]
fn a_javascript_workspace_below_the_package_is_the_root_named() -> Result<(), String> {
    let repo = Fixture::repository(
        "js-boundary",
        &[
            ("Cargo.toml", PACKAGE),
            ("web/package.json", "{\"workspaces\":[\"packages/*\"]}"),
            ("web/src/a.ts", ""),
            ("web/src/g.rs", ""),
        ],
    )?;
    let web = repo.0.join("web");
    let source = web.join("src");
    let resolved = resolve_project_root(&source)?.map(|(root, _)| root);
    assert_eq!(resolved.as_deref(), Some(web.as_path()));
    assert_eq!(enclosing_cargo_package(&source), found(&repo.0, &web));
    // The resolved root itself has no other root to be sent to.
    assert_eq!(enclosing_cargo_package(&web), None);
    Ok(())
}

#[test]
fn a_virtual_workspace_is_named_a_cargo_project() -> Result<(), String> {
    let repo = Fixture::repository(
        "virtual",
        &[
            ("Cargo.toml", "[workspace]\nmembers = []\n"),
            ("scripts/x.rs", ""),
        ],
    )?;
    let enclosing = enclosing_cargo_package(&repo.0.join("scripts")).ok_or("not enclosed")?;
    assert_eq!(enclosing.noun(), "Cargo project");
    let (detail, _) = enclosed_root_limitation(&enclosing);
    assert!(detail.contains("inside the Cargo project at "), "{detail}");
    Ok(())
}

#[test]
fn limitation_text_names_a_short_path_and_falls_back_for_a_long_one() {
    let short = std::env::temp_dir().join("short");
    let (detail, recovery) = enclosed_root_limitation(&EnclosingCargoPackage {
        package_root: short.clone(),
        analysis_root: short,
    });
    assert!(detail.contains("Cargo package at `"), "{detail}");
    assert!(
        recovery.starts_with("Run `ripr check --root "),
        "{recovery}"
    );

    let mut deep = std::env::temp_dir();
    deep.extend(std::iter::repeat_n("segment", 80));
    let (detail, recovery) = enclosed_root_limitation(&EnclosingCargoPackage {
        package_root: deep.clone(),
        analysis_root: deep,
    });
    assert!(detail.chars().count() <= MAX_ANALYSIS_LIMITATION_DETAIL_CHARS);
    assert!(
        detail.contains("inside the Cargo package and has no Cargo.toml"),
        "{detail}"
    );
    assert_eq!(
        recovery,
        "Rerun `ripr check` from the selected directory without `--root`."
    );
}
