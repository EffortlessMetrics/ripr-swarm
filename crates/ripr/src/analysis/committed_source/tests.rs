#![cfg(not(ripr_lib_test_skip = "analysis::committed_source"))]
use super::*;
#[cfg(feature = "lang-typescript")]
use crate::domain::OracleStrength;
// Submodule setup clones a local fixture repository, which the production git
// environment refuses (`GIT_ALLOW_PROTOCOL`).
#[cfg(feature = "lang-typescript")]
use crate::testing::fixture_git::fixture_git_ok;

const DEADLINE: Option<Duration> = Some(Duration::from_mins(1));

/// Cargo names a package folder without the verbatim prefix `\\?\` that
/// `canonicalize` gives. When the run was given yet another name for that
/// folder, the files under Cargo's name were read from the disk.
#[cfg(windows)]
#[test]
fn the_name_cargo_gives_the_root_reads_the_commit() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-plain-root-{}", std::process::id()));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let canonical = root.canonicalize().map_err(|error| error.to_string());
    let removed = std::fs::remove_dir_all(&root).map_err(|error| error.to_string());
    let (canonical, ()) = (canonical?, removed?);
    let plain = crate::analysis::plain_drive_verbatim_path(&canonical, true);
    assert_ne!(plain, canonical);
    let mut overlay = CommittedSourceOverlay::from_entries(&canonical, [("src/draft.rs", None)]);
    overlay.canonical_root = Some(canonical);
    assert!(overlay.serves(&plain));
    with_overlay(Some(Arc::new(overlay)), || {
        assert!(absent_at_head(&plain.join("src/draft.rs")));
        assert!(!absent_at_head(&plain.join("src/lib.rs")));
    });
    Ok(())
}

#[test]
fn vendored_dependency_paths_are_not_user_sources() {
    for vendored in [
        "node_modules/pkg/index.js",
        "web/node_modules/pkg/index.js",
        ".venv/lib/site-packages/dep/mod.py",
        "venv/lib/mod.py",
        "vendor/dep/lib.rs",
        "dist/bundle.js",
        "build/gen.rs",
    ] {
        assert!(is_vendored_dependency_path(vendored), "{vendored}");
    }
    for owned in [
        "src/generated.rs",
        "crates/alpha/src/ignored_gen.rs",
        "crates/alpha/target/bgen.rs",
        "pkg/build/gen.rs",
        "src/distance.rs",
        "src/my_node_modules_helper.rs",
        "build.rs",
        "a/dist/x.rs",
    ] {
        assert!(!is_vendored_dependency_path(owned), "{owned}");
    }
}

/// #17575: build-tool caches are regenerated bundles, not user sources.
#[test]
fn build_tool_cache_paths_are_not_user_sources() {
    for cache in [
        "playwright/.cache/assets/Counter-3f2a.js",
        "web/playwright/.cache/index.html.js",
        ".next/server/app/page.js",
        "apps/site/.nuxt/dist/server.mjs",
        ".svelte-kit/output/client/app.js",
        ".turbo/cache/x.js",
        ".parcel-cache/data.js",
        "node_modules/.vite/deps/react.js",
        ".angular/cache/main.js",
    ] {
        assert!(is_vendored_dependency_path(cache), "{cache}");
    }
    for owned in [
        "playwright/index.ts",
        "src/cache/store.ts",
        "src/cache.ts",
        "src/next/page.ts",
        "src/.cachedir.ts",
    ] {
        assert!(!is_vendored_dependency_path(owned), "{owned}");
    }
}

struct RepoGuard(PathBuf);

impl Drop for RepoGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture_root(name: &str) -> Result<RepoGuard, String> {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-committed-source-{name}-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let guard = RepoGuard(root);
    git(&guard.0, &["init", "--initial-branch=main"])?;
    git(&guard.0, &["config", "user.email", "ripr@example.invalid"])?;
    git(&guard.0, &["config", "user.name", "ripr test"])?;
    git(&guard.0, &["config", "commit.gpgsign", "false"])?;
    Ok(guard)
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = crate::git::run_git_output_with_deadline(root, args, DEADLINE)?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, text).map_err(|error| error.to_string())
}

fn commit_all(root: &Path, message: &str) -> Result<String, String> {
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", message])?;
    git(root, &["rev-parse", "HEAD"])
}

#[test]
fn clean_tree_needs_no_overlay() -> Result<(), String> {
    let repo = fixture_root("clean")?;
    write(&repo.0, "src/lib.rs", "pub fn one() -> u8 { 1 }\n")?;
    commit_all(&repo.0, "base")?;
    let overlay = probe(&repo.0, DEADLINE)?;
    assert!(overlay.is_none(), "clean tree: {overlay:?}");
    // An untracked file no adapter reads changes the analysis only as the
    // target of an `include!` (#21828), so the overlay keeps its name and
    // nothing else.
    write(&repo.0, "notes.txt", "scratch\n")?;
    let overlay = probe(&repo.0, DEADLINE)?.ok_or("the untracked name is kept")?;
    assert!(!overlay.differs_in_analyzed_inputs(), "{overlay:?}");
    assert_eq!(overlay.unrouted.keys().collect::<Vec<_>>(), ["notes.txt"]);
    assert_eq!(overlay.dirty_paths().count(), 0, "{overlay:?}");
    Ok(())
}

#[test]
fn cargo_authority_uses_real_committed_overlay() -> Result<(), String> {
    use crate::analysis::facts::member_crates::MemberCrates;
    let repo = fixture_root("cargo-authority")?;
    let app = "[package]\nname='app'\nversion='0.1.0'\nedition='2021'\nautobins=true\n[dependencies]\nmy_macros={path='../macros'}\n";
    let macros = "[package]\nname='my_macros'\nversion='0.1.0'\n[lib]\nproc-macro=true\n";
    write(&repo.0, "app/Cargo.toml", app)?;
    write(&repo.0, "macros/Cargo.toml", macros)?;
    commit_all(&repo.0, "authority")?;
    let members = MemberCrates::new(&repo.0);
    let bin = Path::new("app/src/bin/worker.rs");
    let macro_file = Path::new("macros/src/lib.rs");
    assert!(members.is_default_binary_root(bin));
    assert!(members.binary_imports_macro(bin, macro_file, "my_macros"));

    // Both target discovery and dependency identity differ on disk. The
    // real git probe, not a synthetic overlay, must recover the HEAD inputs.
    write(
        &repo.0,
        "app/Cargo.toml",
        "[package]\nname='app'\nversion='0.1.0'\nedition='2021'\nautobins=false\n[dependencies]\nmy_macros='1'\n",
    )?;
    assert!(!members.is_default_binary_root(bin));
    assert!(!members.binary_imports_macro(bin, macro_file, "my_macros"));
    let overlay = probe(&repo.0, DEADLINE)?.ok_or("dirty manifest must produce an overlay")?;
    assert!(overlay.dirty_source_paths().is_empty());
    with_overlay(Some(Arc::new(overlay)), || {
        assert!(members.is_default_binary_root(bin));
        assert!(members.binary_imports_macro(bin, macro_file, "my_macros"));
    });

    // A deleted committed manifest still resolves through HEAD; an
    // untracked closer manifest cannot replace the committed package.
    std::fs::remove_file(repo.0.join("app/Cargo.toml")).map_err(|e| e.to_string())?;
    write(
        &repo.0,
        "app/src/Cargo.toml",
        "[package]\nname='other'\nversion='0.1.0'\n",
    )?;
    let overlay =
        probe(&repo.0, DEADLINE)?.ok_or("deleted/untracked manifests must produce an overlay")?;
    with_overlay(Some(Arc::new(overlay)), || {
        assert!(members.is_default_binary_root(bin));
        assert!(members.binary_imports_macro(bin, macro_file, "my_macros"));
    });

    write(&repo.0, ".gitignore", ".cargo/\n")?;
    git(&repo.0, &["add", ".gitignore"])?;
    git(
        &repo.0,
        &["commit", "-q", "-m", "ignore unrelated cargo files"],
    )?;
    write(&repo.0, ".cargo/unrelated", "not a cargo config")?;
    let overlay = probe(&repo.0, DEADLINE)?.ok_or("ignored directory must produce an overlay")?;
    with_overlay(Some(Arc::new(overlay)), || {
        assert!(members.binary_imports_macro(bin, macro_file, "my_macros"));
    });

    // `HEAD` holds no Cargo config, so an uncommitted one says nothing about
    // the commit. Committed, it closes dependency admission again.
    write(
        &repo.0,
        ".cargo/config.toml",
        "[source.crates-io]\nreplace-with='other'\n",
    )?;
    let overlay = probe(&repo.0, DEADLINE)?.ok_or("untracked config must produce an overlay")?;
    with_overlay(Some(Arc::new(overlay)), || {
        assert!(members.binary_imports_macro(bin, macro_file, "my_macros"));
    });
    git(&repo.0, &["add", "-f", ".cargo/config.toml"])?;
    git(&repo.0, &["commit", "-q", "-m", "cargo config"])?;
    let overlay = probe(&repo.0, DEADLINE)?.ok_or("the manifest is still edited")?;
    with_overlay(Some(Arc::new(overlay)), || {
        assert!(!members.binary_imports_macro(bin, macro_file, "my_macros"));
    });

    let inverse = fixture_root("cargo-authority-inverse")?;
    write(
        &inverse.0,
        "app/Cargo.toml",
        &app.replace("autobins=true", "autobins=false"),
    )?;
    write(&inverse.0, "macros/Cargo.toml", macros)?;
    commit_all(&inverse.0, "disabled")?;
    write(&inverse.0, "app/Cargo.toml", app)?;
    let members = MemberCrates::new(&inverse.0);
    assert!(members.is_default_binary_root(bin));
    let overlay =
        probe(&inverse.0, DEADLINE)?.ok_or("dirty inverse manifest must produce an overlay")?;
    with_overlay(Some(Arc::new(overlay)), || {
        assert!(!members.is_default_binary_root(bin));
    });

    let inherited = fixture_root("cargo-authority-inherited")?;
    let workspace = "[workspace]\nmembers=['app','macros']\n[workspace.dependencies]\nmy_macros={path='macros'}\n";
    write(&inherited.0, "Cargo.toml", workspace)?;
    write(
        &inherited.0,
        "app/Cargo.toml",
        "[package]\nname='app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nmy_macros={workspace=true}\n",
    )?;
    write(&inherited.0, "macros/Cargo.toml", macros)?;
    commit_all(&inherited.0, "inherited")?;
    let members = MemberCrates::new(&inherited.0);
    assert!(members.binary_imports_macro(bin, macro_file, "my_macros"));
    write(
        &inherited.0,
        "Cargo.toml",
        &workspace.replace("path='macros'", "path='foreign'"),
    )?;
    assert!(!members.binary_imports_macro(bin, macro_file, "my_macros"));
    let overlay =
        probe(&inherited.0, DEADLINE)?.ok_or("dirty workspace manifest must produce an overlay")?;
    with_overlay(Some(Arc::new(overlay)), || {
        assert!(members.binary_imports_macro(bin, macro_file, "my_macros"));
    });
    Ok(())
}

#[cfg(unix)]
#[test]
fn cargo_manifest_symlinks_remain_unresolved() -> Result<(), String> {
    use std::os::unix::fs::symlink;
    let repo = fixture_root("cargo-manifest-symlink")?;
    write(&repo.0, "target.toml", "[workspace]\n")?;
    symlink("target.toml", repo.0.join("Cargo.toml")).map_err(|e| e.to_string())?;
    commit_all(&repo.0, "symlink")?;
    assert_eq!(
        read_cargo_manifest(&repo.0, Path::new("Cargo.toml"))
            .err()
            .map(|error| error.kind()),
        Some(std::io::ErrorKind::Other)
    );
    std::fs::remove_file(repo.0.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let overlay = probe(&repo.0, DEADLINE)?.ok_or("deleted symlink must produce overlay")?;
    with_overlay(Some(Arc::new(overlay)), || {
        assert_eq!(
            read_cargo_manifest(&repo.0, Path::new("Cargo.toml"))
                .err()
                .map(|error| error.kind()),
            Some(std::io::ErrorKind::Other)
        );
        assert!(
            matches!(read_cargo_manifest(&repo.0, Path::new("new/Cargo.toml")), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
        );
    });
    Ok(())
}

#[cfg(unix)]
#[test]
fn cargo_config_symlink_target_cannot_change_snapshot_binding() -> Result<(), String> {
    use crate::analysis::facts::member_crates::MemberCrates;
    use std::os::unix::fs::symlink;
    let repo = fixture_root("cargo-config-symlink")?;
    write(
        &repo.0,
        "app/Cargo.toml",
        "[package]\nname='app'\nversion='0.1.0'\n[dependencies]\nmy_macros={path='../macros'}\n",
    )?;
    write(
        &repo.0,
        "macros/Cargo.toml",
        "[package]\nname='my_macros'\nversion='0.1.0'\n[lib]\nproc-macro=true\n",
    )?;
    write(&repo.0, ".cargo/overrides.toml", "paths=['foreign']\n")?;
    symlink("overrides.toml", repo.0.join(".cargo/config.toml")).map_err(|e| e.to_string())?;
    commit_all(&repo.0, "config symlink")?;
    write(&repo.0, ".cargo/overrides.toml", "")?;
    let overlay = probe(&repo.0, DEADLINE)?;
    let members = MemberCrates::new(&repo.0);
    with_overlay(overlay.map(Arc::new), || {
        assert!(!members.binary_imports_macro(
            Path::new("app/src/bin/worker.rs"),
            Path::new("macros/src/lib.rs"),
            "my_macros"
        ));
    });
    Ok(())
}

#[cfg(unix)]
#[test]
fn cargo_config_directory_symlink_remains_unresolved() -> Result<(), String> {
    use crate::analysis::facts::member_crates::MemberCrates;
    use std::os::unix::fs::symlink;
    let repo = fixture_root("cargo-config-directory-symlink")?;
    write(
        &repo.0,
        "app/Cargo.toml",
        "[package]\nname='app'\nversion='0.1.0'\n[dependencies]\nmy_macros={path='../macros'}\n",
    )?;
    write(
        &repo.0,
        "macros/Cargo.toml",
        "[package]\nname='my_macros'\nversion='0.1.0'\n[lib]\nproc-macro=true\n",
    )?;
    write(&repo.0, "config-dir/config.toml", "paths=['foreign']\n")?;
    symlink("config-dir", repo.0.join(".cargo")).map_err(|e| e.to_string())?;
    commit_all(&repo.0, "config directory symlink")?;
    write(&repo.0, "config-dir/config.toml", "")?;
    let members = MemberCrates::new(&repo.0);
    let bin = Path::new("app/src/bin/worker.rs");
    let macro_file = Path::new("macros/src/lib.rs");
    assert!(!members.binary_imports_macro(bin, macro_file, "my_macros"));
    std::fs::remove_file(repo.0.join(".cargo")).map_err(|e| e.to_string())?;
    let overlay = probe(&repo.0, DEADLINE)?.ok_or("deleted symlink must produce overlay")?;
    with_overlay(Some(Arc::new(overlay)), || {
        assert!(!members.binary_imports_macro(bin, macro_file, "my_macros"));
    });
    Ok(())
}

/// An untracked source or test file has no `HEAD` content, so the committed
/// view leaves it out instead of reading it as evidence. Untracked files no
/// adapter reads stay out of the dirty set, and a tracked README edit stays
/// out of the note's source subset.
#[test]
fn untracked_source_reads_absent_and_only_source_paths_raise_the_note() -> Result<(), String> {
    let repo = fixture_root("untracked")?;
    write(&repo.0, "src/lib.rs", "pub fn one() -> u8 { 1 }\n")?;
    write(&repo.0, "README.md", "committed\n")?;
    commit_all(&repo.0, "base")?;
    write(&repo.0, "tests/new.rs", "#[test]\nfn t() {}\n")?;
    write(&repo.0, "notes.txt", "scratch\n")?;
    write(&repo.0, "README.md", "edited\n")?;

    let Some(overlay) = probe(&repo.0, DEADLINE)? else {
        return Err("an untracked test file must produce an overlay".to_string());
    };
    assert_eq!(
        overlay.dirty_paths().collect::<Vec<_>>(),
        vec!["tests/new.rs"],
        "only adapter-routed paths: the README edit and notes.txt are not read through the overlay"
    );
    assert_eq!(
        overlay.dirty_source_paths(),
        vec!["tests/new.rs".to_string()],
        "a README edit does not raise the uncommitted-edits note"
    );
    // #5258: the untracked subset is named, so the note can offer the
    // staging repair instead of `--worktree`.
    assert_eq!(
        overlay.untracked_source_paths(),
        vec!["tests/new.rs".to_string()],
        "the untracked test file is named; the tracked README edit is not in the set"
    );
    with_overlay(Some(Arc::new(overlay)), || {
        assert_eq!(
            lookup(&repo.0, Path::new("tests/new.rs")),
            CommittedSourceRead::AbsentAtHead,
            "an untracked test is not committed evidence"
        );
    });
    Ok(())
}

/// #5258: a mixed tree — a tracked edit plus an untracked source file —
/// separates the two in the untracked set, so the note names the files
/// `--worktree` cannot see while the tracked edit keeps its remedy.
#[test]
fn untracked_set_separates_untracked_files_from_tracked_edits() -> Result<(), String> {
    let repo = fixture_root("untracked-mixed")?;
    write(&repo.0, "src/lib.rs", "pub fn one() -> u8 { 1 }\n")?;
    write(&repo.0, "src/kept.rs", "pub fn kept() -> u8 { 2 }\n")?;
    commit_all(&repo.0, "base")?;
    write(&repo.0, "src/lib.rs", "pub fn dirty() -> u8 { 9 }\n")?;
    write(&repo.0, "src/new.rs", "pub fn fresh() {}\n")?;

    let Some(overlay) = probe(&repo.0, DEADLINE)? else {
        return Err("a mixed tree must produce an overlay".to_string());
    };
    assert_eq!(
        overlay.untracked_source_paths(),
        vec!["src/new.rs".to_string()],
        "only the untracked file is named; the tracked edit stays out of the set"
    );
    assert!(
        overlay
            .dirty_source_paths()
            .contains(&"src/lib.rs".to_string())
    );
    Ok(())
}

#[test]
fn dirty_paths_read_head_bytes_and_staged_additions_read_absent() -> Result<(), String> {
    let repo = fixture_root("dirty")?;
    write(&repo.0, "src/lib.rs", "pub fn committed() -> u8 { 1 }\n")?;
    write(&repo.0, "src/moved.rs", "pub fn moved() -> u8 { 2 }\n")?;
    write(&repo.0, "src/clean.rs", "pub fn clean() -> u8 { 3 }\n")?;
    commit_all(&repo.0, "base")?;
    write(&repo.0, "src/lib.rs", "pub fn dirty() -> u8 { 9 }\n")?;
    write(&repo.0, "src/staged_new.rs", "pub fn staged() {}\n")?;
    git(&repo.0, &["add", "src/staged_new.rs"])?;
    git(&repo.0, &["mv", "src/moved.rs", "src/renamed.rs"])?;

    let Some(overlay) = probe(&repo.0, DEADLINE)? else {
        return Err("a dirty tracked tree must produce an overlay".to_string());
    };
    assert_eq!(
        overlay.dirty_paths().collect::<Vec<_>>(),
        vec![
            "src/lib.rs",
            "src/moved.rs",
            "src/renamed.rs",
            "src/staged_new.rs"
        ],
        "both sides of a staged rename and the staged addition are dirty"
    );
    let overlay = Some(Arc::new(overlay));
    with_overlay(overlay, || -> Result<(), String> {
        let listed = names_at(&repo.0.join("src"))?;
        assert_eq!(listed, ["clean.rs", "lib.rs", "moved.rs"]);
        assert_eq!(
            read_source_bytes(&repo.0, Path::new("src/lib.rs")).map_err(|e| e.to_string())?,
            Some(b"pub fn committed() -> u8 { 1 }\n".to_vec()),
            "a dirty path reads its HEAD blob, not the working tree"
        );
        assert_eq!(
            read_source_bytes(&repo.0, Path::new("./src/lib.rs")).map_err(|e| e.to_string())?,
            Some(b"pub fn committed() -> u8 { 1 }\n".to_vec()),
            "path spelling does not bypass the overlay"
        );
        assert_eq!(
            read_source_bytes(&repo.0, Path::new("src/staged_new.rs")).map_err(|e| e.to_string())?,
            None,
            "a staged addition has no committed content"
        );
        assert_eq!(
            read_source_bytes(&repo.0, Path::new("src/clean.rs")).map_err(|e| e.to_string())?,
            Some(b"pub fn clean() -> u8 { 3 }\n".to_vec()),
            "a clean path reads the working tree"
        );
        assert_eq!(
            lookup(&repo.0.join("src"), Path::new("lib.rs")),
            CommittedSourceRead::Worktree,
            "a different root never matches overlay keys"
        );
        Ok(())
    })?;
    assert_eq!(
        read_source_bytes(&repo.0, Path::new("src/lib.rs")).map_err(|e| e.to_string())?,
        Some(b"pub fn dirty() -> u8 { 9 }\n".to_vec()),
        "outside the scope the overlay is uninstalled"
    );
    Ok(())
}

#[test]
fn committed_parent_runner_config_is_checked_for_a_nested_analysis_root() -> Result<(), String> {
    let repo = fixture_root("parent-snapshot-config")?;
    let nested = "apps/[shop]/package";
    write(
        &repo.0,
        &format!("{nested}/src/lib.ts"),
        "export const price = 1;",
    )?;
    write(
        &repo.0,
        "jest.config.cjs",
        "module.exports = {snapshotResolver: './resolver'};",
    )?;
    commit_all(&repo.0, "base")?;
    let root = repo.0.join(nested);
    let check_parent = || -> Result<bool, String> {
        let overlay = probe(&root, DEADLINE)?;
        Ok(overlay.is_some_and(|o| o.snapshot_inputs_differ_in(&root, Path::new(""))))
    };
    assert!(!check_parent()?);
    write(&repo.0, "apps/sibling/jest.config.js", "module.exports={};")?;
    write(&repo.0, "apps/invited.config.js", "module.exports={};")?;
    assert!(
        !check_parent()?,
        "sibling directories and unrelated config names do not reach the package"
    );
    write(&repo.0, "jest.config.cjs", "module.exports = {};")?;
    assert!(
        check_parent()?,
        "an edited parent config must withhold HEAD credit"
    );
    std::fs::remove_file(repo.0.join("jest.config.cjs")).map_err(|e| e.to_string())?;
    assert!(check_parent()?, "a deleted config still exists at HEAD");
    git(&repo.0, &["restore", "jest.config.cjs"])?;
    assert!(!check_parent()?);
    for name in [
        "apps/[shop]/package.json",
        "apps/unit-vitest.config.ts",
        "apps/vitest.workspace.ts",
    ] {
        write(&repo.0, name, "{}")?;
        assert!(check_parent()?, "new runner config {name}");
        std::fs::remove_file(repo.0.join(name)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// #20846: same-worktree runner configs hidden by skip-worktree or
/// assume-unchanged must withhold strong snapshot credit like a superproject
/// config already could.
#[cfg(feature = "lang-typescript")]
#[test]
fn hidden_runner_configs_withhold_snapshot_credit_in_the_same_worktree() -> Result<(), String> {
    const TEST: &str = "import { price } from \"../src/price\";\n\ntest(\"price\", () => {\n  expect(price(150)).toMatchSnapshot();\n});\n";
    const SNAP: &str = "// Jest Snapshot v1, https://jestjs.io/docs/snapshot-testing\n\nexports[`price 1`] = `140`;\n";
    let repo = fixture_root("hidden-runner-snapshot")?;
    write(
        &repo.0,
        "pkg/src/price.ts",
        "export function price(cents: number) { return cents - 10; }\n",
    )?;
    write(&repo.0, "pkg/test/price.test.ts", TEST)?;
    write(&repo.0, "pkg/test/__snapshots__/price.test.ts.snap", SNAP)?;
    write(
        &repo.0,
        "pkg/test/package.json",
        "{ \"scripts\": { \"test\": \"jest --ci\" } }\n",
    )?;
    commit_all(&repo.0, "base")?;
    let analysis = repo.0.join("pkg/test");
    let check_credit = |expected: OracleStrength, case: &str| -> Result<(), String> {
        let overlay = probe(&analysis, DEADLINE)?.map(Arc::new);
        with_overlay(overlay, || {
            assert_eq!(
                crate::analysis::language::committed_snapshot_strengths(
                    &analysis,
                    Path::new("price.test.ts"),
                    TEST,
                ),
                vec![expected],
                "{case}"
            );
        });
        Ok(())
    };
    check_credit(OracleStrength::Strong, "no runner config changes")?;

    write(
        &repo.0,
        "jest.config.cjs",
        "module.exports = {snapshotResolver: './resolver'};",
    )?;
    commit_all(&repo.0, "parent resolver")?;
    for (mark, unmark) in [
        ("--skip-worktree", "--no-skip-worktree"),
        ("--assume-unchanged", "--no-assume-unchanged"),
    ] {
        git(&repo.0, &["update-index", mark, "jest.config.cjs"])?;
        std::fs::remove_file(repo.0.join("jest.config.cjs")).map_err(|e| e.to_string())?;
        assert!(
            git(&repo.0, &["status", "--porcelain"])?.is_empty(),
            "{mark}: removal must be hidden from status"
        );
        check_credit(OracleStrength::Medium, mark)?;
        git(&repo.0, &["update-index", unmark, "jest.config.cjs"])?;
        git(&repo.0, &["restore", "jest.config.cjs"])?;
    }
    std::fs::remove_file(repo.0.join("jest.config.cjs")).map_err(|e| e.to_string())?;
    check_credit(OracleStrength::Medium, "visible parent resolver removal")?;
    git(&repo.0, &["restore", "jest.config.cjs"])?;

    git(&repo.0, &["rm", "-q", "jest.config.cjs"])?;
    commit_all(&repo.0, "drop parent resolver")?;
    check_credit(OracleStrength::Strong, "parent resolver gone")?;

    write(
        &repo.0,
        "pkg/jest.config.cjs",
        "module.exports = {snapshotResolver: './local'};",
    )?;
    commit_all(&repo.0, "resolver under analysis root")?;
    for (mark, unmark) in [
        ("--skip-worktree", "--no-skip-worktree"),
        ("--assume-unchanged", "--no-assume-unchanged"),
    ] {
        git(&repo.0, &["update-index", mark, "pkg/jest.config.cjs"])?;
        write(&repo.0, "pkg/jest.config.cjs", "module.exports = {};")?;
        assert!(
            git(&repo.0, &["status", "--porcelain", "pkg/jest.config.cjs"])?.is_empty(),
            "{mark}: edit must be hidden from status"
        );
        check_credit(OracleStrength::Medium, &format!("under-root config {mark}"))?;
        git(&repo.0, &["update-index", unmark, "pkg/jest.config.cjs"])?;
        git(&repo.0, &["restore", "pkg/jest.config.cjs"])?;
    }
    git(&repo.0, &["rm", "-q", "pkg/jest.config.cjs"])?;
    commit_all(&repo.0, "drop resolver under analysis root")?;

    write(&repo.0, "pkg/notes.txt", "scratch\n")?;
    commit_all(&repo.0, "notes")?;
    git(
        &repo.0,
        &["update-index", "--skip-worktree", "pkg/notes.txt"],
    )?;
    write(&repo.0, "pkg/notes.txt", "changed\n")?;
    check_credit(
        OracleStrength::Strong,
        "unrelated skip-worktree file does not demote",
    )?;

    write(
        &repo.0,
        "packages/shop/src/price.ts",
        "export function price(cents: number) { return cents - 10; }\n",
    )?;
    write(&repo.0, "packages/shop/test/price.test.ts", TEST)?;
    write(
        &repo.0,
        "packages/shop/test/__snapshots__/price.test.ts.snap",
        SNAP,
    )?;
    write(
        &repo.0,
        "packages/shop/jest.config.cjs",
        "module.exports = {};\n",
    )?;
    commit_all(&repo.0, "descendant package resolver")?;
    let check_descendant_from_repo_root =
        |expected: OracleStrength, case: &str| -> Result<(), String> {
            let overlay = probe(&repo.0, DEADLINE)?.map(Arc::new);
            with_overlay(overlay, || {
                assert_eq!(
                    crate::analysis::language::committed_snapshot_strengths(
                        &repo.0,
                        Path::new("packages/shop/test/price.test.ts"),
                        TEST,
                    ),
                    vec![expected],
                    "{case}"
                );
            });
            Ok(())
        };
    check_descendant_from_repo_root(OracleStrength::Strong, "repo-root probe clean descendant")?;
    for (mark, unmark) in [
        ("--skip-worktree", "--no-skip-worktree"),
        ("--assume-unchanged", "--no-assume-unchanged"),
    ] {
        git(
            &repo.0,
            &["update-index", mark, "packages/shop/jest.config.cjs"],
        )?;
        std::fs::remove_file(repo.0.join("packages/shop/jest.config.cjs"))
            .map_err(|e| e.to_string())?;
        assert!(
            git(
                &repo.0,
                &["status", "--porcelain", "packages/shop/jest.config.cjs"]
            )?
            .is_empty(),
            "{mark}: descendant removal hidden from status"
        );
        check_descendant_from_repo_root(
            OracleStrength::Medium,
            &format!("repo-root hidden descendant config {mark}"),
        )?;
        git(
            &repo.0,
            &["update-index", unmark, "packages/shop/jest.config.cjs"],
        )?;
        git(&repo.0, &["restore", "packages/shop/jest.config.cjs"])?;
    }
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn submodule_snapshot_requires_clean_ancestor_configs_and_a_matching_gitlink() -> Result<(), String>
{
    let source = fixture_root("snapshot-submodule-source")?;
    write(&source.0, "pkg/src/lib.ts", "export const price = 1;")?;
    commit_all(&source.0, "child")?;
    let repo = fixture_root("snapshot-superproject")?;
    let source_path = source.0.to_str().ok_or("non-UTF-8 fixture path")?;
    fixture_git_ok(
        &repo.0,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            source_path,
            "apps/child",
        ],
    )?;
    write(
        &repo.0,
        "jest.config.cjs",
        "module.exports = {snapshotResolver: './resolver'};",
    )?;
    write(&repo.0, ".gitignore", "apps/unit-vitest.config.ts\n")?;
    commit_all(&repo.0, "parent")?;
    let child = repo.0.join("apps/child");
    let check = |expected: bool| -> Result<(), String> {
        for root in [&child, &child.join("pkg")] {
            let overlay = probe(root, DEADLINE)?;
            let changed = overlay.is_some_and(|o| o.superproject_unverified);
            assert_eq!(changed, expected, "root {}", root.display());
        }
        Ok(())
    };
    check(false)?;
    write(
        &repo.0,
        "apps/sibling/jest.config.js",
        "module.exports = {};",
    )?;
    check(false)?;
    write(&repo.0, "jest.config.cjs", "module.exports = {};")?;
    check(true)?;
    std::fs::remove_file(repo.0.join("jest.config.cjs")).map_err(|e| e.to_string())?;
    check(true)?;
    git(&repo.0, &["restore", "jest.config.cjs"])?;
    write(&repo.0, "apps/unit-vitest.config.ts", "export default {};")?;
    check(true)?;
    std::fs::remove_file(repo.0.join("apps/unit-vitest.config.ts")).map_err(|e| e.to_string())?;
    check(false)?;
    git(
        &child,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "unrecorded child",
        ],
    )?;
    check(true)?;
    git(&repo.0, &["add", "apps/child"])?;
    check(true)?;
    commit_all(&repo.0, "update tracked child")?;
    check(false)
}

/// The credit itself, not only the overlay flag. No runner config is on disk
/// in any case below, so nothing but the superproject check can withhold it.
#[cfg(feature = "lang-typescript")]
#[test]
fn submodule_snapshot_credit_requires_a_verified_superproject() -> Result<(), String> {
    const TEST: &str = "import { price } from \"../src/price\";\n\ntest(\"price\", () => {\n  expect(price(150)).toMatchSnapshot();\n});\n";
    let source = fixture_root("snapshot-credit-source")?;
    write(&source.0, "test/price.test.ts", TEST)?;
    write(
        &source.0,
        "test/__snapshots__/price.test.ts.snap",
        "// Jest Snapshot v1, https://jestjs.io/docs/snapshot-testing\n\nexports[`price 1`] = `140`;\n\n",
    )?;
    commit_all(&source.0, "child")?;
    let repo = fixture_root("snapshot-credit-superproject")?;
    let source_path = source.0.to_str().ok_or("non-UTF-8 fixture path")?;
    fixture_git_ok(
        &repo.0,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            source_path,
            "apps/child",
        ],
    )?;
    // Selected by the `*.config.*` pathspec, but no runner reads it.
    write(&repo.0, "local.config.yaml", "debug: false\n")?;
    commit_all(&repo.0, "parent without runner configs")?;
    let child = repo.0.join("apps/child");
    let check = |expected: OracleStrength, case: &str| -> Result<(), String> {
        let overlay = probe(&child, DEADLINE)?.map(Arc::new);
        with_overlay(overlay, || {
            assert_eq!(
                crate::analysis::language::committed_snapshot_strengths(
                    &child,
                    Path::new("test/price.test.ts"),
                    TEST,
                ),
                vec![expected],
                "{case}"
            );
            // The superproject verdict stays with the snapshot reader: other
            // manifest readers of the root are not told its inputs differ.
            assert!(!snapshot_inputs_differ_in(&child, Path::new("")), "{case}");
        });
        Ok(())
    };
    check(OracleStrength::Strong, "verified superproject")?;
    for (mark, unmark) in [
        ("--skip-worktree", "--no-skip-worktree"),
        ("--assume-unchanged", "--no-assume-unchanged"),
    ] {
        git(&repo.0, &["update-index", mark, "local.config.yaml"])?;
        check(OracleStrength::Strong, "hidden file no runner reads")?;
        git(&repo.0, &["update-index", unmark, "local.config.yaml"])?;
    }

    write(
        &repo.0,
        "jest.config.cjs",
        "module.exports = {snapshotResolver: './resolver'};",
    )?;
    commit_all(&repo.0, "parent resolver")?;
    for (mark, unmark) in [
        ("--skip-worktree", "--no-skip-worktree"),
        ("--assume-unchanged", "--no-assume-unchanged"),
    ] {
        git(&repo.0, &["update-index", mark, "jest.config.cjs"])?;
        std::fs::remove_file(repo.0.join("jest.config.cjs")).map_err(|e| e.to_string())?;
        assert!(
            git(&repo.0, &["status", "--porcelain"])?.is_empty(),
            "{mark}: fixture must hide the removal from status"
        );
        check(OracleStrength::Medium, mark)?;
        git(&repo.0, &["update-index", unmark, "jest.config.cjs"])?;
        git(&repo.0, &["restore", "jest.config.cjs"])?;
    }
    git(&repo.0, &["rm", "-q", "jest.config.cjs"])?;
    commit_all(&repo.0, "remove parent resolver")?;
    check(OracleStrength::Strong, "committed removal")?;

    git(
        &child,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "unrecorded child",
        ],
    )?;
    check(OracleStrength::Medium, "child ahead of the gitlink")?;
    commit_all(&repo.0, "record child")?;
    check(OracleStrength::Strong, "recorded child")
}

/// The check climbs every submodule level: a config changed only in the
/// outermost superproject withholds credit from a child two levels down.
#[cfg(feature = "lang-typescript")]
#[test]
fn nested_submodule_snapshot_is_checked_up_to_the_outermost_superproject() -> Result<(), String> {
    const TEST: &str = "import { price } from \"../src/price\";\n\ntest(\"price\", () => {\n  expect(price(150)).toMatchSnapshot();\n});\n";
    let child_source = fixture_root("snapshot-nested-child-source")?;
    write(&child_source.0, "test/price.test.ts", TEST)?;
    write(
        &child_source.0,
        "test/__snapshots__/price.test.ts.snap",
        "// Jest Snapshot v1, https://jestjs.io/docs/snapshot-testing\n\nexports[`price 1`] = `140`;\n\n",
    )?;
    commit_all(&child_source.0, "child")?;
    let add = |repo: &Path, source: &Path, path: &str| -> Result<(), String> {
        let source = source.to_str().ok_or("non-UTF-8 fixture path")?;
        fixture_git_ok(
            repo,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                source,
                path,
            ],
        )
    };
    let mid_source = fixture_root("snapshot-nested-mid-source")?;
    add(&mid_source.0, &child_source.0, "child")?;
    commit_all(&mid_source.0, "mid")?;
    let repo = fixture_root("snapshot-nested-outer")?;
    add(&repo.0, &mid_source.0, "mid")?;
    fixture_git_ok(
        &repo.0,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--recursive",
            "-q",
        ],
    )?;
    commit_all(&repo.0, "outer without runner configs")?;
    let child = repo.0.join("mid/child");
    assert!(child.join(".git").is_file(), "fixture needs a pointer");
    assert!(
        repo.0.join("mid/.git").is_file(),
        "fixture needs a second pointer"
    );
    let check = |unverified: bool, expected: OracleStrength, case: &str| -> Result<(), String> {
        let overlay = probe(&child, DEADLINE)?.map(Arc::new);
        assert_eq!(
            overlay.as_ref().is_some_and(|o| o.superproject_unverified),
            unverified,
            "{case}"
        );
        with_overlay(overlay, || {
            assert_eq!(
                crate::analysis::language::committed_snapshot_strengths(
                    &child,
                    Path::new("test/price.test.ts"),
                    TEST,
                ),
                vec![expected],
                "{case}"
            );
        });
        Ok(())
    };
    check(false, OracleStrength::Strong, "verified at both levels")?;
    write(
        &repo.0,
        "jest.config.cjs",
        "module.exports = {snapshotResolver: './resolver'};",
    )?;
    commit_all(&repo.0, "outer resolver")?;
    std::fs::remove_file(repo.0.join("jest.config.cjs")).map_err(|e| e.to_string())?;
    check(
        true,
        OracleStrength::Medium,
        "outer resolver removed locally",
    )?;
    git(&repo.0, &["restore", "jest.config.cjs"])?;
    git(
        &repo.0,
        &["update-index", "--skip-worktree", "jest.config.cjs"],
    )?;
    std::fs::remove_file(repo.0.join("jest.config.cjs")).map_err(|e| e.to_string())?;
    check(
        true,
        OracleStrength::Medium,
        "outer resolver removal hidden",
    )
}

/// A plain linked worktree has a `.git` pointer file but no superproject. A
/// root spelling without a final name (`.`, `src/..`) must not change that.
#[cfg(feature = "lang-typescript")]
#[test]
fn linked_worktree_snapshot_is_verified_however_the_root_is_spelled() -> Result<(), String> {
    const TEST: &str = "import { price } from \"../src/price\";\n\ntest(\"price\", () => {\n  expect(price(150)).toMatchSnapshot();\n});\n";
    let repo = fixture_root("snapshot-worktree-main")?;
    write(&repo.0, "src/price.ts", "export const price = 1;")?;
    write(&repo.0, "test/price.test.ts", TEST)?;
    write(
        &repo.0,
        "test/__snapshots__/price.test.ts.snap",
        "// Jest Snapshot v1, https://jestjs.io/docs/snapshot-testing\n\nexports[`price 1`] = `140`;\n\n",
    )?;
    commit_all(&repo.0, "base")?;
    let linked = RepoGuard(repo.0.with_extension("linked"));
    let linked_path = linked.0.to_str().ok_or("non-UTF-8 fixture path")?;
    git(&repo.0, &["worktree", "add", "-q", "--detach", linked_path])?;
    assert!(linked.0.join(".git").is_file(), "fixture needs a pointer");
    // Inside the main checkout the enclosing index is consulted, and it holds
    // no gitlink for the worktree. `repo` removes it on drop.
    let inner = repo.0.join("inner-linked");
    let inner_path = inner.to_str().ok_or("non-UTF-8 fixture path")?;
    git(&repo.0, &["worktree", "add", "-q", "--detach", inner_path])?;
    assert!(inner.join(".git").is_file(), "fixture needs a pointer");
    // `src/..` stands in for the CLI's "." without changing this process's
    // directory: neither has a file name.
    for root in [
        linked.0.clone(),
        linked.0.join("src/.."),
        linked.0.join(""),
        inner,
    ] {
        let overlay = probe(&root, DEADLINE)?;
        assert!(overlay.is_none(), "root {}: {overlay:?}", root.display());
        assert_eq!(
            crate::analysis::language::committed_snapshot_strengths(
                &root,
                Path::new("test/price.test.ts"),
                TEST,
            ),
            vec![OracleStrength::Strong],
            "root {}",
            root.display()
        );
    }
    Ok(())
}

#[test]
fn nested_root_keys_are_relative_to_the_analyzed_root() -> Result<(), String> {
    let repo = fixture_root("nested")?;
    write(
        &repo.0,
        "crate_a/src/lib.rs",
        "pub fn nested() -> u8 { 1 }\n",
    )?;
    write(&repo.0, "outside.rs", "pub fn outside() -> u8 { 1 }\n")?;
    commit_all(&repo.0, "base")?;
    write(
        &repo.0,
        "crate_a/src/lib.rs",
        "pub fn nested() -> u8 { 2 }\n",
    )?;
    write(&repo.0, "outside.rs", "pub fn outside() -> u8 { 2 }\n")?;
    let root = repo.0.join("crate_a");
    let Some(overlay) = probe(&root, DEADLINE)? else {
        return Err("the nested dirty file must produce an overlay".to_string());
    };
    assert_eq!(
        overlay.dirty_paths().collect::<Vec<_>>(),
        vec!["src/lib.rs"],
        "keys drop the repository prefix and exclude paths outside the root"
    );
    with_overlay(Some(Arc::new(overlay)), || {
        assert_eq!(
            lookup(&root, Path::new("src/lib.rs")),
            CommittedSourceRead::Committed(b"pub fn nested() -> u8 { 1 }\n".to_vec())
        );
    });
    Ok(())
}

#[test]
fn porcelain_parser_pairs_rename_sources_and_rejects_malformed_records() -> Result<(), String> {
    let parsed = parse_porcelain_z(b" M a.rs\0R  new.rs\0old.rs\0A  added.rs\0", "")?;
    assert_eq!(parsed.dirty, vec!["a.rs", "new.rs", "old.rs", "added.rs"]);
    assert!(
        parsed.untracked.is_empty(),
        "no `??` record: the untracked set stays empty"
    );
    // Review of #4442: only routed paths are kept, so an unrelated edited
    // binary, README or non-UTF-8 name costs no blob load and cannot fail
    // the probe; ignored routed files and ignored directories are kept.
    let parsed = parse_porcelain_z(
        b" M \xffdata.bin\0 M README.md\0R  src/lib.rs\0notes.txt\0!! build/\0!! tests/local.rs\0!! local.log\0",
        "",
    )?;
    assert_eq!(parsed.dirty, vec!["src/lib.rs"]);
    assert_eq!(parsed.ignored_files, vec!["tests/local.rs"]);
    assert_eq!(parsed.ignored_directories, vec!["build"]);
    // #14315: ripr's self-ignoring output tree, at the top or under a nested
    // root, is not source; a similarly named authored path still counts.
    let parsed = parse_porcelain_z(
        b"!! target/ripr/cache/\0!! target/ripr/.gitignore\0!! app/target/ripr/cache/\0!! app/target/ripr/x.rs\0!! target/ripr-notes/\0!! src/target/riprx.rs\0",
        "",
    )?;
    assert_eq!(parsed.ignored_directories, vec!["target/ripr-notes"]);
    assert_eq!(parsed.ignored_files, vec!["src/target/riprx.rs"]);
    // #5258: `??` records are untracked. They stay in the dirty set (the
    // overlay reads them absent at HEAD) and are named for the output layer,
    // so the note can distinguish them from the `--worktree`-visible edits.
    let parsed = parse_porcelain_z(b"?? src/new.rs\0 M src/kept.rs\0?? notes.txt\0", "")?;
    assert_eq!(parsed.dirty, vec!["src/new.rs", "src/kept.rs"]);
    assert_eq!(parsed.untracked, vec!["src/new.rs"]);
    assert!(
        parse_porcelain_z(b"M\0", "").is_err(),
        "a truncated record fails closed"
    );
    assert!(
        parse_porcelain_z(b" M \xff.rs\0", "").is_err(),
        "a tracked non-UTF-8 routed path fails closed"
    );
    let parsed = parse_porcelain_z(
        b"?? apps/\xff.config.ts\0 M apps/nested/src/a.ts\0",
        "apps/nested",
    )?;
    assert_eq!(parsed.dirty, vec!["apps/nested/src/a.ts"]);
    assert!(parsed.untracked.is_empty());
    assert!(
        parse_porcelain_z(b"?? apps/nested/\xff.config.ts\0", "apps/nested").is_err(),
        "in-root untracked non-UTF-8 routed config fails closed"
    );
    assert!(
        parse_porcelain_z(b"!! apps/nested/\xff.config.ts\0", "apps/nested").is_err(),
        "in-root ignored non-UTF-8 routed config fails closed"
    );
    let outside = parse_porcelain_z(b"!! apps/\xff.config.ts\0", "apps/nested")?;
    assert!(
        outside.ignored_files.is_empty(),
        "outside-root ignored non-UTF-8 is skipped explicitly"
    );
    let outside_utf8 = parse_porcelain_z(b"!! apps/jest.config.js\0", "apps/nested")?;
    assert_eq!(
        outside_utf8.ignored_files,
        vec!["apps/jest.config.js"],
        "outside-root valid UTF-8 ignored routed files are still recorded"
    );
    Ok(())
}

#[test]
fn porcelain_parser_records_unrouted_snapshot_inputs() -> Result<(), String> {
    // RIPR-SPEC-0258: `.snap` files, `package.json` and runner configs
    // decide the committed-snapshot reading, so edited, untracked, ignored
    // and renamed-away ones are recorded, routed (`.js` / `.ts` configs) or
    // not; routed ones also keep their source entries.
    let parsed = parse_porcelain_z(
        b" M test/__snapshots__/a.test.ts.snap ?? package.json !! jest.config.js R  vite.config.ts vitest.config.ts  M README.md  M src/a.ts ",
        "",
    )?;
    assert_eq!(
        parsed.snapshot_inputs,
        vec![
            "test/__snapshots__/a.test.ts.snap",
            "package.json",
            "jest.config.js",
            "vite.config.ts",
            "vitest.config.ts",
        ]
    );
    assert_eq!(
        parsed.dirty.join(" "),
        "package.json vite.config.ts vitest.config.ts src/a.ts"
    );
    assert_eq!(parsed.ignored_files, vec!["jest.config.js"]);
    assert_eq!(parsed.untracked, Vec::<String>::new());
    Ok(())
}

#[test]
fn snapshot_inputs_differ_only_in_their_own_directory() {
    let root = std::env::temp_dir().join("ripr-committed-source-snapshot-inputs");
    let mut overlay = CommittedSourceOverlay::from_entries(&root, [])
        .with_snapshot_inputs(&["test/__snapshots__/a.test.ts.snap", "package.json"]);
    overlay.ignored.directories = vec!["build".to_string()];
    let overlay = Some(Arc::new(overlay));
    with_overlay(overlay, || {
        assert!(snapshot_inputs_differ_in(
            &root,
            Path::new("test/__snapshots__")
        ));
        assert!(snapshot_inputs_differ_in(&root, Path::new("")));
        assert!(!snapshot_inputs_differ_in(&root, Path::new("test")));
        assert!(!snapshot_inputs_differ_in(
            &root,
            Path::new("src/__snapshots__")
        ));
        // A directory inside an ignored one holds nothing `HEAD` has.
        assert!(snapshot_inputs_differ_in(
            &root,
            Path::new("build/__snapshots__")
        ));
        assert!(!snapshot_inputs_differ_in(&root, Path::new("src")));
        // Another root is not this overlay's.
        assert!(!snapshot_inputs_differ_in(
            Path::new("/elsewhere"),
            Path::new("")
        ));
    });
    assert!(!snapshot_inputs_differ_in(&root, Path::new("")));
    // With nothing dirty at the root, the root does not differ.
    let clean = CommittedSourceOverlay::from_entries(&root, [])
        .with_snapshot_inputs(&["test/__snapshots__/a.test.ts.snap"]);
    with_overlay(Some(Arc::new(clean)), || {
        assert!(!snapshot_inputs_differ_in(&root, Path::new("")));
    });
}

/// The committed-range diff binds line numbers to HEAD content. A dirty,
/// line-shifted working copy of the changed file must not move the probe
/// onto the uncommitted bytes.
#[test]
fn committed_range_analysis_binds_to_committed_content_of_a_dirty_file() -> Result<(), String> {
    let repo = fixture_root("pipeline")?;
    write(
        &repo.0,
        "Cargo.toml",
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &repo.0,
        "src/lib.rs",
        "pub fn base_value() -> u8 {\n    0\n}\n",
    )?;
    let base = commit_all(&repo.0, "base")?;
    let committed = "pub fn base_value() -> u8 {\n    0\n}\n\npub fn committed_threshold(value: i32) -> bool {\n    value >= 10\n}\n";
    write(&repo.0, "src/lib.rs", committed)?;
    commit_all(&repo.0, "committed change")?;
    // Fixture construction: the committed diff adds `value >= 10` at line 6.
    let committed_line = committed
        .lines()
        .position(|line| line.contains("value >= 10"))
        .map(|index| index + 1);
    assert_eq!(
        committed_line,
        Some(6),
        "fixture must place the predicate on line 6"
    );
    // Dirty the file: shifted lines put a different predicate on line 6.
    write(
        &repo.0,
        "src/lib.rs",
        "pub fn dirty_one() -> u8 {\n    1\n}\n\npub fn dirty_gate(flag: i32) -> bool {\n    flag < 3\n}\n\npub fn base_value() -> u8 {\n    0\n}\n\npub fn committed_threshold(value: i32) -> bool {\n    value >= 10\n}\n",
    )?;
    assert!(
        !git(&repo.0, &["status", "--porcelain", "--untracked-files=no"])?.is_empty(),
        "fixture must leave src/lib.rs dirty"
    );

    let options = crate::analysis::AnalysisOptions {
        root: repo.0.clone(),
        base: Some(base),
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: DEADLINE,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let result = crate::analysis::run_analysis_with_oracle_policy(
        &options,
        &crate::config::OraclePolicy::default(),
        &[crate::analysis::language::LanguageId::Rust],
    )?;
    let observed = result
        .findings
        .iter()
        .map(|finding| {
            format!(
                "{}:{} owner={:?} expr={}",
                finding.probe.location.file.display(),
                finding.probe.location.line,
                finding.probe.owner,
                finding.probe.expression
            )
        })
        .collect::<Vec<_>>();
    assert!(
        result.findings.iter().any(|finding| {
            finding.probe.location.line == 6
                && finding.probe.expression.contains("value >= 10")
                && finding
                    .probe
                    .owner
                    .as_ref()
                    .is_some_and(|owner| format!("{owner:?}").contains("committed_threshold"))
        }),
        "the committed predicate must bind at its committed line and owner: {observed:?}"
    );
    assert!(
        result.findings.iter().all(|finding| {
            !finding.probe.expression.contains("flag")
                && finding
                    .probe
                    .owner
                    .as_ref()
                    .is_none_or(|owner| !format!("{owner:?}").contains("dirty"))
        }),
        "no finding may bind to uncommitted bytes: {observed:?}"
    );
    Ok(())
}

/// Review of #4442: the workspace authority re-reads a file to confirm the
/// indexed facts are current. In committed-history mode the index holds `HEAD`
/// bytes for a dirty path, so that re-read must go through the overlay, and
/// must resolve it from the authority's canonical root; a direct working-tree
/// read rejects every dirty file's test-target evidence.
#[test]
fn workspace_authority_confirms_committed_bytes_of_a_dirty_file() -> Result<(), String> {
    use crate::analysis::facts::{FileFacts, WorkspaceRootAuthority};
    let repo = fixture_root("authority")?;
    let committed_lib = "pub fn gate(v: i32) -> bool { v >= 10 }\n";
    let committed_test = "#[test]\nfn gate_boundary() { assert!(crate::gate(10)); }\n";
    write(
        &repo.0,
        "Cargo.toml",
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &repo.0,
        "src/lib.rs",
        "pub fn gate(v: i32) -> bool { v > 99 }\n",
    )?;
    write(&repo.0, "tests/gate.rs", "#[test]\nfn edited() {}\n")?;
    let files = [
        ("src/lib.rs", committed_lib),
        ("tests/gate.rs", committed_test),
    ]
    .into_iter()
    .map(|(path, source)| {
        (
            PathBuf::from(path),
            FileFacts {
                path: PathBuf::from(path),
                source: source.into(),
                ..FileFacts::default()
            },
        )
    })
    .collect();
    let validates = || {
        WorkspaceRootAuthority::from_index(&repo.0, &files).validates_target(
            Path::new("tests/gate.rs"),
            Path::new("src/lib.rs"),
            committed_test,
        )
    };
    assert!(
        !validates(),
        "fixture: without an overlay the edited working tree must not match"
    );
    // A non-canonical spelling of the root, as the CLI may pass it.
    let spelled_root = repo.0.join("src").join("..");
    let overlay = CommittedSourceOverlay::from_entries(
        &spelled_root,
        [
            ("src/lib.rs", Some(committed_lib.as_bytes())),
            ("tests/gate.rs", Some(committed_test.as_bytes())),
        ],
    );
    assert!(
        with_overlay(Some(Arc::new(overlay)), validates),
        "the authority must confirm committed bytes through the overlay"
    );
    Ok(())
}

/// Review of #4442: Git status omits ignored files by default, but discovery
/// walks the disk without `.gitignore`, so an ignored local test was read as
/// committed evidence. Ignored routed files and files under an ignored
/// directory read absent; a force-added tracked file there keeps its
/// working-tree read; and none of them raises the uncommitted-edits note.
/// Also runs the probe with no deadline (`--git-timeout 0`).
#[test]
fn ignored_sources_read_absent_unless_tracked() -> Result<(), String> {
    let repo = fixture_root("ignored")?;
    write(&repo.0, ".gitignore", "tests/local.rs\nscratch/\nout/\n")?;
    write(&repo.0, "src/lib.rs", "pub fn one() -> u8 { 1 }\n")?;
    write(&repo.0, "out2/lib.rs", "pub fn two() -> u8 { 2 }\n")?;
    write(&repo.0, "scratch/kept.rs", "pub fn kept() {}\n")?;
    git(&repo.0, &["add", "-f", "scratch/kept.rs"])?;
    commit_all(&repo.0, "base")?;
    write(&repo.0, "tests/local.rs", "#[test]\nfn local() {}\n")?;
    write(&repo.0, "scratch/probe.rs", "#[test]\nfn probe() {}\n")?;
    // `out/` holds no tracked file, so status reports it as one `out/`
    // record and the directory-prefix branch decides its files.
    write(&repo.0, "out/gen/out.rs", "#[test]\nfn generated() {}\n")?;
    let overlay = probe(&repo.0, None)?.ok_or("ignored sources need an overlay")?;
    assert_eq!(
        overlay.lookup(&repo.0, Path::new("tests/local.rs")),
        CommittedSourceRead::AbsentAtHead
    );
    assert_eq!(
        overlay.lookup(&repo.0, Path::new("scratch/probe.rs")),
        CommittedSourceRead::AbsentAtHead
    );
    assert_eq!(
        overlay.lookup(&repo.0, Path::new("scratch/kept.rs")),
        CommittedSourceRead::Worktree
    );
    assert_eq!(
        overlay.lookup(&repo.0, Path::new("out/gen/out.rs")),
        CommittedSourceRead::AbsentAtHead
    );
    // A sibling that only shares the directory's prefix is not inside it.
    assert_eq!(
        overlay.lookup(&repo.0, Path::new("out2/lib.rs")),
        CommittedSourceRead::Worktree
    );
    assert_eq!(
        overlay.lookup(&repo.0, Path::new("src/lib.rs")),
        CommittedSourceRead::Worktree
    );
    assert!(overlay.dirty_source_paths().is_empty());
    Ok(())
}

/// #7467: the ignored disclosure set names the ignored routed files — the
/// ignored-file records plus routed files walked from ignored directories —
/// while tracked force-added files, unignored siblings, and non-ignored
/// untracked files stay out of it. The combined working-tree probe splits
/// the untracked and ignored halves from one status call.
#[test]
fn ignored_source_paths_name_files_and_directories_but_not_tracked_or_untracked()
-> Result<(), String> {
    let repo = fixture_root("ignored-disclosure")?;
    write(&repo.0, ".gitignore", "tests/local.rs\nscratch/\nout/\n")?;
    write(&repo.0, "src/lib.rs", "pub fn one() -> u8 { 1 }\n")?;
    write(&repo.0, "out2/lib.rs", "pub fn two() -> u8 { 2 }\n")?;
    write(&repo.0, "scratch/kept.rs", "pub fn kept() {}\n")?;
    git(&repo.0, &["add", "-f", "scratch/kept.rs"])?;
    commit_all(&repo.0, "base")?;
    write(&repo.0, "tests/local.rs", "#[test]\nfn local() {}\n")?;
    write(&repo.0, "scratch/probe.rs", "#[test]\nfn probe() {}\n")?;
    write(&repo.0, "out/gen/out.rs", "#[test]\nfn generated() {}\n")?;
    // A non-ignored untracked file belongs to the untracked half, not the
    // ignored half; an ignored non-source file is not routed at all.
    write(&repo.0, "src/fresh.rs", "pub fn fresh() {}\n")?;
    write(&repo.0, "scratch/notes.txt", "scratch\n")?;

    let Some(overlay) = probe(&repo.0, DEADLINE)? else {
        return Err("ignored sources need an overlay".to_string());
    };
    assert_eq!(
        overlay.ignored_source_paths(),
        vec![
            "out/gen/out.rs".to_string(),
            "scratch/probe.rs".to_string(),
            "tests/local.rs".to_string(),
        ],
        "ignored file plus ignored-directory contents, ordered; the tracked force-add, the unignored sibling, and the plain untracked file stay out"
    );
    assert_eq!(
        overlay.untracked_source_paths(),
        vec!["src/fresh.rs".to_string()],
        "the non-ignored untracked file stays in the untracked set"
    );

    let (untracked, ignored) = untracked_and_ignored_routed_paths(&repo.0, DEADLINE)?;
    assert_eq!(untracked, vec!["src/fresh.rs".to_string()]);
    assert_eq!(
        ignored,
        vec![
            "out/gen/out.rs".to_string(),
            "scratch/probe.rs".to_string(),
            "tests/local.rs".to_string(),
        ],
        "the working-tree probe splits the same halves from one status call"
    );
    Ok(())
}

/// The non-UTF-8 path refusal must name the recovery without announcing every
/// record class as tracked: the same `utf8_path` message covers ignored,
/// untracked, snapshot-input and rename-original paths, so the prefix may not
/// claim a class the caller never passed (#10568). This contract is on the
/// byte-level function, so the assertion runs on every host.
#[test]
fn non_utf8_path_refusal_names_recovery_without_claiming_tracked() -> Result<(), String> {
    let error = match utf8_path(b"\xff\xfe_bad.rs") {
        Ok(named) => return Err(format!("expected a refusal, got a UTF-8 path `{named}`")),
        Err(error) => error,
    };
    for needle in [
        "is not valid UTF-8",
        "`git mv` and commit the rename",
        "plain filesystem rename",
    ] {
        assert!(
            error.contains(needle),
            "refusal is missing `{needle}`: {error}"
        );
    }
    assert!(
        !error.contains("tracked path"),
        "the shared refusal must not announce every record class as tracked: {error}"
    );
    Ok(())
}

/// #7708 item 11: end-to-end `probe` on a repo where only a snapshot input
/// (or `package.json`) differs from `HEAD`.
#[test]
fn probe_records_snapshot_inputs_without_routed_dirty_paths() -> Result<(), String> {
    let repo = fixture_root("probe-snapshot-only")?;
    write(
        &repo.0,
        "test/price.test.ts",
        "test('price', () => { expect(1).toMatchSnapshot(); });\n",
    )?;
    write(
        &repo.0,
        "test/__snapshots__/price.test.ts.snap",
        "// Jest Snapshot v1\n\nexports[`price 1`] = `1`;\n",
    )?;
    write(
        &repo.0,
        "test/package.json",
        "{ \"scripts\": { \"test\": \"jest --ci\" } }\n",
    )?;
    commit_all(&repo.0, "base")?;
    write(
        &repo.0,
        "test/__snapshots__/price.test.ts.snap",
        "// Jest Snapshot v1\n\nexports[`price 1`] = `2`;\n",
    )?;

    let snap_overlay = probe(&repo.0, DEADLINE)?
        .ok_or("a dirty `.snap` alone must install a committed-source overlay")?;
    assert!(
        snap_overlay.dirty_paths().next().is_none(),
        "the `.snap` is not routed"
    );
    with_overlay(Some(Arc::new(snap_overlay)), || {
        assert!(
            snapshot_inputs_differ_in(&repo.0, Path::new("test/__snapshots__")),
            "the edited snap must demote tests under its snapshot directory"
        );
        assert!(!snapshot_inputs_differ_in(&repo.0, Path::new("src")));
    });

    git(
        &repo.0,
        &["checkout", "--", "test/__snapshots__/price.test.ts.snap"],
    )?;
    write(
        &repo.0,
        "test/package.json",
        "{ \"scripts\": { \"test\": \"jest -u\" } }\n",
    )?;
    let config_overlay = probe(&repo.0, DEADLINE)?
        .ok_or("a dirty runner `package.json` alone must install an overlay")?;
    assert_eq!(
        config_overlay.dirty_paths().collect::<Vec<_>>(),
        vec!["test/package.json"],
        "committed config inputs load HEAD bytes into the overlay for #19515"
    );
    assert!(
        config_overlay.dirty_source_paths().is_empty(),
        "package.json is not adapter-routed"
    );
    with_overlay(Some(Arc::new(config_overlay)), || {
        assert!(snapshot_inputs_differ_in(&repo.0, Path::new("test")));
    });
    Ok(())
}

/// #7708 item 12: ignored and deleted snapshot inputs are recorded on a
/// committed-history probe, not only edited or untracked ones.
#[test]
fn probe_records_ignored_and_deleted_snapshot_inputs() -> Result<(), String> {
    let repo = fixture_root("probe-snapshot-ignored-deleted")?;
    write(&repo.0, ".gitignore", "test/__snapshots__/\n")?;
    write(
        &repo.0,
        "test/price.test.ts",
        "test('price', () => { expect(1).toMatchSnapshot(); });\n",
    )?;
    write(
        &repo.0,
        "test/__snapshots__/price.test.ts.snap",
        "// Jest Snapshot v1\n\nexports[`price 1`] = `1`;\n",
    )?;
    // The directory is ignored, so the tracked snapshot needs a forced add.
    git(
        &repo.0,
        &["add", "-f", "test/__snapshots__/price.test.ts.snap"],
    )?;
    commit_all(&repo.0, "tracked snap")?;
    write(
        &repo.0,
        "test/__snapshots__/local.snap",
        "// Jest Snapshot v1\n\nexports[`local 1`] = `9`;\n",
    )?;

    let ignored_overlay =
        probe(&repo.0, DEADLINE)?.ok_or("ignored snapshot input must produce an overlay")?;
    with_overlay(Some(Arc::new(ignored_overlay)), || {
        assert!(snapshot_inputs_differ_in(
            &repo.0,
            Path::new("test/__snapshots__")
        ));
    });

    // Isolate deletion from the ignored-input branch: otherwise local.snap
    // keeps the ignored directory dirty even if deletion tracking regresses.
    std::fs::remove_file(repo.0.join("test/__snapshots__/local.snap"))
        .map_err(|error| error.to_string())?;
    let clean_overlay = probe(&repo.0, DEADLINE)?;
    with_overlay(clean_overlay.map(Arc::new), || {
        assert!(!snapshot_inputs_differ_in(
            &repo.0,
            Path::new("test/__snapshots__")
        ));
    });

    git(&repo.0, &["rm", "test/__snapshots__/price.test.ts.snap"])?;
    let deleted_overlay =
        probe(&repo.0, DEADLINE)?.ok_or("deleted snapshot input must produce an overlay")?;
    with_overlay(Some(Arc::new(deleted_overlay)), || {
        assert!(snapshot_inputs_differ_in(
            &repo.0,
            Path::new("test/__snapshots__")
        ));
    });
    Ok(())
}

/// #14104: a bare repository resolves a base but has no work tree, so the
/// status read fails with Git's "must be run in a work tree". That carries
/// the bare-repository message and its next action (check out a work tree),
/// not the raw probe failure. The work tree it was cloned from is the control.
#[test]
fn bare_repository_reports_its_work_tree_next_action() -> Result<(), String> {
    let repo = fixture_root("bare-source")?;
    write(&repo.0, "src/lib.rs", "pub fn one() -> u8 { 1 }\n")?;
    commit_all(&repo.0, "base")?;
    assert!(probe(&repo.0, DEADLINE)?.is_none(), "control: a work tree");

    let bare = RepoGuard(repo.0.with_extension("bare.git"));
    let bare_arg = bare.0.to_string_lossy().to_string();
    // Fixture setup: the trusted fixture runner allows the local `file`
    // transport that ripr's own git calls refuse (#17489).
    crate::testing::fixture_git::fixture_git_ok(
        &repo.0,
        &["clone", "-q", "--bare", ".", &bare_arg],
    )?;
    // Fixture check: bare, and the committed base resolves there.
    assert_eq!(
        git(&bare.0, &["rev-parse", "--is-bare-repository"])?,
        "true"
    );
    git(&bare.0, &["rev-parse", "--verify", "main^{commit}"])?;

    let Err(error) = probe(&bare.0, DEADLINE) else {
        return Err("a bare repository has no work tree to probe".to_string());
    };
    assert!(
        matches!(
            error.check_failure_kind(),
            Some(crate::core_error::CheckFailureKind::RepositoryRootUnusable)
        ),
        "{error:?}"
    );
    let message = error.to_string();
    assert_eq!(message, crate::analysis::bare_repository_message(&bare.0));
    // #15297 review: the route names the bare repository itself, so it works
    // from any directory, instead of a bare `git worktree add` that would
    // act on whatever repository the caller stands in.
    assert!(message.contains("git --git-dir="), "{message}");
    assert!(message.contains(" worktree add <path>"), "{message}");
    assert!(!message.contains("committed-source probe"), "{message}");
    Ok(())
}

/// Removes the scratch root on every exit path, including a failed setup.
struct ScratchRoot(std::path::PathBuf);

impl Drop for ScratchRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// #17333: when ripr's `target/ripr` cache creates `target/` before cargo
/// does, cargo writes no `CACHEDIR.TAG`, so the build output under it was
/// disclosed as gitignored source with a `git add -f` repair. Cargo's
/// `.rustc_info.json`, or a profile's `.cargo-lock` when the rustc-info cache
/// is off, marks the directory as build output too.
#[test]
fn cargo_markers_without_cachedir_tag_mark_target_as_build_output() -> Result<(), String> {
    let out = "target/debug/build/serde-x/out/private.rs";
    for marker in [".rustc_info.json", "debug/.cargo-lock"] {
        let scratch = ScratchRoot(std::env::temp_dir().join(format!(
            "ripr-cargo-build-output-{}",
            crate::testing::unique_temp_suffix()
        )));
        let target = scratch.0.join("target");
        std::fs::create_dir_all(target.join("ripr"))
            .map_err(|err| format!("create target/ripr: {err}"))?;
        std::fs::create_dir_all(target.join("debug"))
            .map_err(|err| format!("create target/debug: {err}"))?;
        // Negative control: ripr's cache and an empty profile directory alone
        // do not make `target/` cargo's.
        assert!(
            !is_cargo_build_output(&scratch.0, out),
            "an unmarked target/ stays authored content"
        );
        std::fs::write(target.join(marker), "").map_err(|err| format!("write {marker}: {err}"))?;
        assert!(is_cargo_build_output(&scratch.0, out), "{marker}");
        assert!(
            !is_cargo_build_output(&scratch.0, "crates/alpha/target/gen.rs"),
            "a nested target/ inside a crate stays disclosed"
        );
    }
    Ok(())
}

#[test]
fn toolchain_files_are_cargo_authority_inputs() {
    // #19134 row 6: a dirty toolchain file must be served from `HEAD`, like
    // a dirty manifest, when committed history is analysed.
    for path in [
        "rust-toolchain.toml",
        "rust-toolchain",
        "member/rust-toolchain.toml",
        "Cargo.toml",
        ".cargo/config.toml",
    ] {
        assert!(cargo_authority_input(path.as_bytes()), "{path}");
    }
    for path in ["rust-toolchain.md", "docs/toolchain.toml", "README.md"] {
        assert!(!cargo_authority_input(path.as_bytes()), "{path}");
    }
}

/// Every kind of ignored file that is not a hand-written source stays out of
/// the list, also when Git reports it as its own record instead of inside an
/// ignored directory.
#[test]
fn ignored_file_records_leave_out_tool_output_and_unrouted_files() -> Result<(), String> {
    let repo = fixture_root("ignored-records")?;
    write(&repo.0, ".gitignore", "*.log\nlocal_*.rs\n")?;
    write(&repo.0, "src/lib.rs", "pub fn one() -> u8 { 1 }\n")?;
    for tracked in ["vendor/kept.rs", "target/kept.rs"] {
        write(&repo.0, tracked, "pub fn kept() {}\n")?;
    }
    commit_all(&repo.0, "base")?;
    write(&repo.0, "target/CACHEDIR.TAG", "")?;
    write(&repo.0, "run.log", "")?;
    let source = "#[test]\nfn local() {}\n";
    write(&repo.0, "vendor/local_dependency.rs", source)?;
    write(&repo.0, "target/local_build.rs", source)?;
    write(&repo.0, "tests/local_probe.rs", source)?;
    write(
        &repo.0,
        "tests/local_generated.rs",
        &format!("// @generated by a tool\n{source}"),
    )?;
    let overlay = probe(&repo.0, DEADLINE)?.ok_or("ignored files need an overlay")?;
    let recorded = &overlay.ignored.files;
    for path in ["vendor/local_dependency.rs", "target/local_build.rs"] {
        assert!(recorded.contains(path), "control: {path} is a file record");
    }
    assert_eq!(overlay.ignored_source_paths(), ["tests/local_probe.rs"]);
    Ok(())
}

#[test]
fn an_ignored_authority_file_is_absent_from_the_commit_of_the_served_root() -> Result<(), String> {
    let repo = fixture_root("ignored-authority")?;
    let config = Path::new(".cargo/config.toml");
    let ignored_authority_file_is_absent = |root: &Path, at: &Path| absent_at_head(&root.join(at));
    let absent = |root: &Path, overlay: CommittedSourceOverlay, path: &Path| {
        with_overlay(Some(Arc::new(overlay)), || {
            ignored_authority_file_is_absent(root, path)
        })
    };
    let ignoring = |entries: Vec<(&'static str, Option<&'static [u8]>)>| {
        let mut overlay = CommittedSourceOverlay::from_entries(&repo.0, entries);
        overlay.ignored.directories = vec![".cargo".to_string()];
        overlay
    };

    assert!(absent(&repo.0, ignoring(Vec::new()), config));
    assert!(!ignored_authority_file_is_absent(&repo.0, config));
    assert!(
        !absent(&repo.0, ignoring(Vec::new()), Path::new("app/Cargo.toml")),
        "a path that is not ignored says nothing about the file"
    );
    assert!(
        absent(
            &repo.0,
            ignoring(vec![(".cargo/config.toml", None)]),
            config
        ),
        "an explicit entry records a file the commit does not hold"
    );
    assert!(
        !absent(&repo.0.join("src"), ignoring(Vec::new()), config),
        "the overlay does not speak for another root"
    );
    write(&repo.0, ".cargo/config.toml", "[build]\n")?;
    assert!(
        absent(&repo.0, ignoring(Vec::new()), config),
        "an ignored config file on disk is not in the commit"
    );
    Ok(())
}

#[cfg(feature = "lang-typescript")]
#[test]
fn ignored_untracked_paths_cover_ignored_files_and_not_their_neighbours() -> Result<(), String> {
    let repo = fixture_root("ignored-untracked")?;
    write(&repo.0, "app/.gitignore", "out/\nlocal.js\nmixed/\n")?;
    write(&repo.0, "app/out2/index.js", "export {};\n")?;
    write(&repo.0, "app/mixed/kept.js", "export {};\n")?;
    git(&repo.0, &["add", "-f", "app/mixed/kept.js"])?;
    commit_all(&repo.0, "base")?;
    write(&repo.0, "app/out/index.js", "export {};\n")?;
    write(&repo.0, "app/local.js", "export {};\n")?;
    write(&repo.0, "app/mixed/emitted.js", "export {};\n")?;
    write(&repo.0, "app/fresh.js", "export {};\n")?;

    let ignored = ignored_untracked_paths(&repo.0.join("app")).ok_or("git must answer")?;
    let answers = [
        "out/index.js",
        "local.js",
        "mixed/emitted.js",
        "mixed/kept.js",
        "out2/index.js",
        "fresh.js",
    ]
    .map(|path| (path, ignored.contains(path)));
    assert_eq!(
        answers,
        [
            ("out/index.js", true),
            ("local.js", true),
            ("mixed/emitted.js", true),
            ("mixed/kept.js", false),
            ("out2/index.js", false),
            ("fresh.js", false),
        ]
    );
    Ok(())
}

/// Git skips a stub `.git` directory and answers for the repository above it.
/// That answer is about other files, so it must read as unknown.
#[test]
fn a_stub_git_directory_makes_the_tracked_files_unknown() -> Result<(), String> {
    let repo = fixture_root("stub-git")?;
    write(&repo.0, "app/view.snap", "one\n")?;
    commit_all(&repo.0, "base")?;
    let app = repo.0.join("app");
    let tracked = tracked_snapshot_files(&app).ok_or("control: git answers without the stub")?;
    assert!(tracked.contains("view.snap"));
    std::fs::create_dir(app.join(".git")).map_err(|error| error.to_string())?;
    assert_eq!(tracked_snapshot_files(&app), None);
    Ok(())
}

/// #20414: unchanged paths are answered from one `HEAD` listing. It must give
/// each path the answer a per-path `ls-tree` gave, at a top-level and a
/// nested root, and a name that is not UTF-8 must not spoil the others.
#[test]
fn head_presence_of_unchanged_paths_reads_the_committed_listing() -> Result<(), String> {
    let repo = fixture_root("head-listing")?;
    let root = repo.0.as_path();
    write(root, ".gitignore", "node_modules/\n")?;
    write(root, "src/lib.rs", "pub fn one() {}\n")?;
    write(root, "pkg/src/index.ts", "export const one = 1;\n")?;
    write(root, "pkg/tsconfig.json", "{}\n")?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            root.join("pkg/tsconfig.json"),
            std::fs::Permissions::from_mode(0o755),
        )
        .map_err(|error| error.to_string())?;
        std::os::unix::fs::symlink("src/lib.rs", root.join("link.rs"))
            .map_err(|error| error.to_string())?;
        // Some filesystems refuse such a name; the rest of the test holds.
        let _refused = std::fs::write(
            root.join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt")),
            "x\n",
        );
    }
    commit_all(root, "base")?;
    write(root, "node_modules/dep/index.js", "module.exports = 1;\n")?;

    for (selected, cases) in [
        (
            root.to_path_buf(),
            &[
                ("src/lib.rs", true),
                ("pkg/tsconfig.json", true),
                ("src", false),
                ("src/missing.rs", false),
                ("tsconfig.json", false),
                ("link.rs", false),
                ("node_modules/dep/index.js", false),
            ][..],
        ),
        (
            root.join("pkg"),
            &[
                ("src/index.ts", true),
                ("tsconfig.json", true),
                ("src", false),
                ("jsconfig.json", false),
                ("pkg/tsconfig.json", false),
            ][..],
        ),
    ] {
        write(
            &selected,
            "node_modules/dep/index.js",
            "module.exports = 1;\n",
        )?;
        let overlay = probe(&selected, DEADLINE)
            .map_err(|error| error.to_string())?
            .ok_or("an ignored directory must install the overlay")?;
        with_overlay(Some(Arc::new(overlay)), || {
            for (path, expected) in cases {
                assert_eq!(
                    head_regular_file_present(&selected, &selected.join(path)),
                    Some(*expected),
                    "{path} under {}",
                    selected.display()
                );
            }
        });
    }
    Ok(())
}

/// #21828: an unrouted dirty path is known by name, read at `HEAD` on
/// demand, and kept out of the disclosed dirty set.
#[test]
fn unrouted_dirty_paths_read_head_without_being_disclosed() -> Result<(), String> {
    let repo = fixture_root("unrouted")?;
    let root = &repo.0;
    write(root, "src/tw.in", "head")?;
    commit_all(root, "fragment")?;
    write(root, "src/tw.in", "edited")?;
    write(root, "src/new.in", "untracked")?;
    let overlay = probe(root, DEADLINE)
        .map_err(|error| error.to_string())?
        .ok_or("an edited fragment must install an overlay")?;
    assert_eq!(overlay.dirty_paths().count(), 0);
    assert!(overlay.untracked_source_paths().is_empty());
    assert!(!overlay.differs_in_analyzed_inputs());
    with_overlay(Some(Arc::new(overlay)), || {
        let read = |path: &str| read_include_fragment(root, Path::new(path), 64);
        assert_eq!(read("src/tw.in"), FragmentRead::Bytes(b"head".to_vec()));
        assert_eq!(read("src/new.in"), FragmentRead::RefusedAtHead);
        assert_eq!(read("src/missing.in"), FragmentRead::Unread);
        assert_eq!(
            read_include_fragment(root, Path::new("src/tw.in"), 3),
            FragmentRead::Unread
        );
        assert!(!unsupported_head_object(root, Path::new("src/new.in")));
    });
    Ok(())
}

/// #21828: when git cannot read `HEAD`, the path is refused with the reason,
/// never read from the working tree or reported absent.
#[test]
fn an_unreadable_unrouted_head_is_an_error() -> Result<(), String> {
    let repo = fixture_root("unrouted-unread")?;
    let root = &repo.0;
    write(root, "src/tw.in", "edited")?;
    let mut overlay = CommittedSourceOverlay::from_entries(root, []);
    let unread = OnceLock::new();
    unread
        .set(UnroutedHead::Unread("no answer".to_string()))
        .map_err(|_already_set| "fresh cell".to_string())?;
    overlay.unrouted.insert("src/tw.in".to_string(), unread);
    with_overlay(Some(Arc::new(overlay)), || {
        let path = Path::new("src/tw.in");
        assert_eq!(read_source_bytes(root, path).ok(), None);
        assert!(unsupported_head_object(root, path));
        assert_eq!(
            read_include_fragment(root, path, 64),
            FragmentRead::RefusedAtHead
        );
    });
    Ok(())
}

fn committed_repo(name: &str, files: &[(&str, &str)]) -> Result<RepoGuard, String> {
    let guard = fixture_root(name)?;
    for (path, text) in files {
        write(&guard.0, path, text)?;
    }
    commit_all(&guard.0, "initial")?;
    Ok(guard)
}

#[test]
fn a_joined_path_reads_the_analysed_commit() -> Result<(), String> {
    let files = [
        ("kept/a.py", ""),
        ("kept/n.so", ""),
        ("Cargo.toml", "committed"),
    ];
    let repo = committed_repo("absent-at-head", &files)?;
    let root = &repo.0;
    std::fs::remove_file(root.join("kept/n.so")).map_err(|error| error.to_string())?;
    let edited = "kept/draft.pyd Cargo.toml pytest.ini draft/b.py kept/b.py";
    for path in edited.split(' ') {
        write(root, path, "worktree")?;
    }
    let overlay = probe(root, DEADLINE)?.ok_or("the tree is dirty")?;
    with_overlay(Some(Arc::new(overlay)), || {
        assert!(absent_at_head(&root.join("kept/b.py")));
        assert!(!absent_at_head(&root.join("kept/a.py")));
        assert!(directory_absent_at_head(&root.join("draft")));
        assert!(!directory_absent_at_head(&root.join("kept")));
        assert!(!exists_at(&root.join("draft")));
        assert!(exists_at(&root.join("kept")));
        let read =
            |path| crate::bounded_input::read_metadata_toml(root.join(path)).map_err(|e| e.kind());
        assert_eq!(read("Cargo.toml").as_deref(), Ok("committed"));
        assert_eq!(read("pytest.ini"), Err(std::io::ErrorKind::NotFound));
        assert_eq!(names_at(&root.join("kept"))?, ["a.py", "n.so"]);
        Ok::<_, String>(())
    })?;
    assert!(!absent_at_head(&root.join("kept/b.py")), "no overlay");
    Ok(())
}

/// Cargo is asked about the committed manifests in a copy that holds them,
/// and its answer names the analysed root.
#[test]
fn cargo_metadata_runs_beside_the_committed_manifests() -> Result<(), String> {
    let manifest = "[package]\nname = \"a\"\nversion = \"0.0.0\"\n\n[workspace]\n";
    let files = [("Cargo.toml", manifest), ("tests/a.rs", "")];
    let repo = committed_repo("head-cargo-root", &files)?;
    let root = &repo.0;
    write(root, "Cargo.toml", "[[[")?;
    write(root, "tests/draft.rs", "")?;
    std::fs::remove_file(root.join("tests/a.rs")).map_err(|error| error.to_string())?;
    let overlay = Arc::new(probe(root, DEADLINE)?.ok_or("the tree is dirty")?);
    let copy = with_overlay(Some(overlay), || match cargo_metadata_root(root) {
        CargoMetadataRoot::Head(copy) => Ok(copy),
        _ => Err("the committed layout was not laid out".to_string()),
    })?;
    let path = copy.path().to_path_buf();
    // Cargo would obey a configuration above the copy. The checkout running
    // this test has one, and its temporary directory is inside it.
    let mut checkout = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors();
    let configured = |above: &Path| above.join(".cargo/config.toml").exists();
    assert!(!checkout.any(|above| path.starts_with(above) && configured(above)));
    let text = std::fs::read_to_string(path.join("Cargo.toml")).map_err(|e| e.to_string())?;
    assert_eq!(text, manifest);
    assert!(path.join("tests/a.rs").is_file());
    assert!(!path.join("tests/draft.rs").exists());
    let mut answer = serde_json::json!([path.join("Cargo.toml")]);
    copy.relocate(&mut answer);
    let real = root.canonicalize().map_err(|error| error.to_string())?;
    let real = crate::analysis::plain_drive_verbatim_path(&real, cfg!(windows));
    assert_eq!(answer, serde_json::json!([real.join("Cargo.toml")]));
    drop(copy);
    assert!(!path.exists(), "the copy is removed with the run");
    Ok(())
}

fn names_at(directory: &Path) -> Result<Vec<String>, String> {
    let entries = read_dir_at(directory).and_then(Iterator::collect::<std::io::Result<Vec<_>>>);
    let entries = entries.map_err(|error| error.to_string())?;
    let names = (entries.iter()).map(|entry| entry.file_name().to_string_lossy().into_owned());
    Ok(names.collect::<BTreeSet<_>>().into_iter().collect())
}

/// A link in a committed directory's place may lead out of the repository.
#[cfg(unix)]
#[test]
fn a_link_in_place_of_a_committed_directory_lists_the_commit() -> Result<(), String> {
    let files = [("src/a.ts", ""), ("src/in/b.ts", ""), ("root.ts", "")];
    let repo = committed_repo("linked-away", &files)?;
    let outside = fixture_root("linked-away-outside")?;
    for path in ["a.ts", "secret.ts", "in/other.ts"] {
        write(&outside.0, path, "")?;
    }
    let source = repo.0.join("src");
    std::fs::remove_dir_all(&source).map_err(|error| error.to_string())?;
    std::os::unix::fs::symlink(&outside.0, &source).map_err(|error| error.to_string())?;
    let overlay = probe(&repo.0, DEADLINE)?.ok_or("the tree is dirty")?;
    with_overlay(Some(Arc::new(overlay)), || {
        assert_eq!(names_at(&source)?, ["a.ts", "in"]);
        assert_eq!(names_at(&source.join("in"))?, ["b.ts"]);
        assert!(names_at(&repo.0)?.contains(&"src".to_string()));
        Ok(())
    })
}

/// Walks stop at an entry cap, so a listing must not read past what they take.
#[test]
fn a_listing_reads_the_disk_only_as_far_as_its_caller() {
    let read = std::cell::Cell::new(0);
    let kind = EntryKind::File;
    let disk = (0..100).map(|index| {
        read.set(read.get() + 1);
        let path = PathBuf::from(format!("{index}.ts"));
        Ok(SnapshotEntry { path, kind })
    });
    let committed = BTreeMap::from([("1.ts".to_string(), kind), ("lost.ts".to_string(), kind)]);
    let mut listing = list_at_head(PathBuf::new(), disk, committed);
    assert_eq!(listing.by_ref().take(2).count(), 2);
    assert_eq!(read.get(), 2);
    assert_eq!(listing.count(), 99, "each name once, the lost one included");
}

#[test]
fn an_ignored_folder_outside_the_root_with_another_encoding_is_skipped() -> Result<(), String> {
    let outside_directory = parse_porcelain_z(
        b"!! apps/\xff-build/\0!! apps/nested/dist/\0",
        "apps/nested",
    )?;
    assert_eq!(
        outside_directory.ignored_directories,
        vec!["apps/nested/dist"],
        "an ignored folder outside the root whose name is not UTF-8 hides none inside it"
    );
    Ok(())
}
