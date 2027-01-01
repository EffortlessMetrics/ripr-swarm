//! Owned fixture copies keep host configuration outside corpus runs.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_WORKSPACE: AtomicU64 = AtomicU64::new(0);

/// Inherited repository selectors that would point a command run in the copy
/// at the checkout's repository instead of the copy's own `.git`.
pub(super) const GIT_REPOSITORY_SELECTORS: [&str; 5] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_COMMON_DIR",
];

pub(super) struct FixtureWorkspace {
    root: PathBuf,
    removed: bool,
}

/// Whether `fixture` names a corpus fixture the runner copies: a non-empty
/// path of plain components, relative to the working directory.
pub(super) fn is_owned_copy_path(fixture: &Path) -> bool {
    !fixture.as_os_str().is_empty()
        && fixture
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

impl FixtureWorkspace {
    pub(super) fn create(fixture: &Path) -> Result<Self, String> {
        // Corpus and scaffold callers use relative paths. Preserve those exact
        // CLI paths instead of silently rewriting absolute or escaping roots.
        if !is_owned_copy_path(fixture) {
            return Err(format!(
                "fixture path must be a normal relative path: {}",
                fixture.display()
            ));
        }
        let parent = std::path::absolute("target/ripr/fixture-workspaces")
            .map_err(|error| format!("resolve fixture staging directory: {error}"))?;
        fs::create_dir_all(&parent)
            .map_err(|error| format!("create fixture staging directory: {error}"))?;
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT_WORKSPACE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).map_err(|error| format!("create {}: {error}", root.display()))?;
        let workspace = Self {
            root,
            removed: false,
        };
        // Copy the whole fixture so fixture-local parent config and sibling
        // inputs remain available. Never copy generated build/cache directories.
        copy_tree(fixture, &workspace.root.join(fixture))?;
        // The copy mirrors what the in-place run saw above the fixture: the
        // checkout's root manifest (a workspace that does not claim fixture
        // inputs, so a fixture `input/` stays a standalone project for repair
        // starts) and a Git top-level whose committed tree holds the fixture,
        // so git-backed surfaces (analyzed revisions, the clean-tree repair
        // prerequisite, repository-relative annotation paths) read the same
        // state. The repository's `.git` is also the configuration boundary
        // that keeps the checkout's root `ripr.toml` out (#16130).
        if Path::new("Cargo.toml").is_file() {
            fs::copy("Cargo.toml", workspace.root.join("Cargo.toml"))
                .map_err(|error| format!("copy fixture workspace manifest: {error}"))?;
        }
        for args in [
            &["init", "--quiet", "--initial-branch=main"][..],
            &["add", "--all"][..],
            &["commit", "--quiet", "--no-verify", "--message", "fixture"][..],
        ] {
            workspace.git(args)?;
        }
        Ok(workspace)
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        let mut full = [
            "-c",
            "user.name=ripr-fixture",
            "-c",
            "user.email=ripr-fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ]
        .map(str::to_string)
        .to_vec();
        full.extend(args.iter().map(|arg| arg.to_string()));
        crate::run::capture_process_output_in(
            "git",
            &full,
            Some(&self.root),
            &[],
            &GIT_REPOSITORY_SELECTORS,
            &[],
        )
        .map(|_| ())
        .map_err(|error| format!("stage fixture workspace repository: {}", error.message))
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    pub(super) fn cleanup(&mut self) -> Result<(), String> {
        fs::remove_dir_all(&self.root).map_err(|error| {
            format!("remove fixture workspace {}: {error}", self.root.display())
        })?;
        self.removed = true;
        Ok(())
    }
}

impl Drop for FixtureWorkspace {
    fn drop(&mut self) {
        if !self.removed
            && let Err(error) = self.cleanup()
        {
            eprintln!("{error}");
        }
    }
}

fn copy_tree(source: &Path, destination: &Path) -> Result<(), String> {
    let source_kind = fs::symlink_metadata(source)
        .map_err(|error| format!("inspect fixture directory {}: {error}", source.display()))?
        .file_type();
    if !source_kind.is_dir() {
        return Err(format!(
            "unsupported fixture directory: {}",
            source.display()
        ));
    }
    fs::create_dir_all(destination)
        .map_err(|error| format!("create {}: {error}", destination.display()))?;
    for entry in
        fs::read_dir(source).map_err(|error| format!("read {}: {error}", source.display()))?
    {
        let entry = entry.map_err(|error| format!("read fixture entry: {error}"))?;
        let kind = entry
            .file_type()
            .map_err(|error| format!("inspect fixture entry: {error}"))?;
        if kind.is_dir() && entry.file_name() == "target" {
            continue;
        }
        let target = destination.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)
                .map_err(|error| format!("copy fixture entry: {error}"))?;
        } else {
            return Err(format!(
                "unsupported fixture entry: {}",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_retains_target_files_but_omits_target_directories() -> Result<(), String> {
        let path = std::env::temp_dir().join(format!(
            "ripr-fixture-copy-{}-{}",
            std::process::id(),
            NEXT_WORKSPACE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).map_err(|error| format!("create copy fixture: {error}"))?;
        let mut owner = FixtureWorkspace {
            root: path,
            removed: false,
        };
        let result = (|| {
            let source = owner.root().join("source");
            fs::create_dir_all(source.join("nested/target"))
                .map_err(|error| format!("create target directory: {error}"))?;
            fs::write(source.join("target"), "source file")
                .map_err(|error| format!("write target file: {error}"))?;
            fs::write(source.join("nested/target/generated"), "cache")
                .map_err(|error| format!("write generated file: {error}"))?;
            let destination = owner.root().join("copy");
            copy_tree(&source, &destination)?;
            if fs::read_to_string(destination.join("target"))
                .map_err(|error| format!("read retained target file: {error}"))?
                != "source file"
                || destination.join("nested/target").exists()
            {
                return Err("fixture copy confused source files with generated directories".into());
            }
            if copy_tree(&source.join("target"), &owner.root().join("invalid")).is_ok() {
                return Err("fixture copy accepted a non-directory root".into());
            }
            Ok(())
        })();
        let cleanup = owner.cleanup();
        match (result, cleanup) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
            (Err(error), Err(cleanup)) => Err(format!("{error}; {cleanup}")),
        }
    }

    #[test]
    fn workspace_is_its_own_committed_git_top_level() -> Result<(), String> {
        // Relative to the test's working directory, as corpus callers pass.
        let fixture = PathBuf::from(format!(
            "target/ripr-fixture-workspace-test-{}-{}/fixture",
            std::process::id(),
            NEXT_WORKSPACE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(fixture.join("input/src"))
            .map_err(|error| format!("create source fixture: {error}"))?;
        fs::write(
            fixture.join("input/src/lib.rs"),
            "pub fn one() -> u8 { 1 }\n",
        )
        .map_err(|error| format!("write source fixture: {error}"))?;
        let mut workspace = FixtureWorkspace::create(&fixture)?;
        let input = workspace.root().join(&fixture).join("input");
        let git = |args: &[&str]| {
            let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
            crate::run::capture_process_output_in("git", &args, Some(&input), &[], &[], &[])
                .map(|out| String::from_utf8_lossy(&out).trim().to_string())
                .map_err(|error| error.message)
        };
        let result = (|| {
            let top = fs::canonicalize(git(&["rev-parse", "--show-toplevel"])?)
                .map_err(|error| error.to_string())?;
            let root = fs::canonicalize(workspace.root()).map_err(|error| error.to_string())?;
            if top != root {
                return Err(format!("copy resolved git top-level {}", top.display()));
            }
            let status = git(&["status", "--porcelain", "--untracked-files=all"])?;
            if !status.is_empty() {
                return Err(format!("copy tree is not committed clean: {status}"));
            }
            let tracked = git(&["ls-files", "--full-name", "src/lib.rs"])?;
            if tracked != format!("{}/input/src/lib.rs", fixture.display()) {
                return Err(format!("fixture tracked as `{tracked}`"));
            }
            Ok(())
        })();
        let cleanup = workspace.cleanup();
        let _ = fs::remove_dir_all(fixture.parent().unwrap_or(&fixture));
        result.and(cleanup)
    }
}
