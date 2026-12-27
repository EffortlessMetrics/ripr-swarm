//! Julia package boundaries and file roles, from paths and `Project.toml`.

use super::classify::Suite;
use super::index::{SourceFile, SourceIndex};
use super::slashed;
use super::syntax;
use super::workspace::JuliaWorkspace;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// `src/` or an extension under `ext/`.
    Source,
    Test,
    Other,
}

pub(super) struct Package {
    /// Workspace-relative directory of the package; empty at the root.
    root: PathBuf,
    pub(super) index: SourceIndex,
    pub(super) suite: Suite,
    unread: Vec<(String, String)>,
    pub(super) unread_tests: Vec<(String, String)>,
}

impl Package {
    pub(super) fn unread_source(&self, path: &str) -> Option<&str> {
        self.unread
            .iter()
            .find(|(unread, _)| unread == path)
            .map(|(_, reason)| reason.as_str())
    }

    pub(super) fn verify_command(&self) -> String {
        let project = if self.root.as_os_str().is_empty() {
            ".".to_string()
        } else {
            slashed(&self.root)
        };
        format!("julia --project={project} -e 'using Pkg; Pkg.test()'")
    }
}

/// The nearest directory above `path` that holds a Julia project file and a
/// `src` directory, or the workspace root.
pub(super) fn package_root(workspace: &Path, path: &Path) -> PathBuf {
    path.ancestors()
        .skip(1)
        .find(|dir| {
            let dir = workspace.join(dir);
            ["Project.toml", "JuliaProject.toml"]
                .iter()
                .any(|name| dir.join(name).is_file())
                && dir.join("src").is_dir()
        })
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

pub(super) fn role(root: &Path, path: &Path) -> Role {
    let inside = path.strip_prefix(root).unwrap_or(path);
    match inside
        .components()
        .next()
        .and_then(|c| c.as_os_str().to_str())
    {
        Some("src" | "ext") => Role::Source,
        Some("test" | "tests") => Role::Test,
        _ => Role::Other,
    }
}

pub(super) fn load(
    workspace_root: &Path,
    root: &Path,
    workspace: &JuliaWorkspace,
) -> Result<Package, String> {
    let mut sources = Vec::new();
    let mut tests = Vec::new();
    let mut unread = Vec::new();
    let mut unread_tests = Vec::new();
    let mut opaque_tests = Vec::new();
    for (path, text) in &workspace.sources {
        crate::analysis::cancellation::checkpoint()?;
        if !path.starts_with(root) || package_root(workspace_root, path) != root {
            continue;
        }
        let role = role(root, path);
        if role == Role::Other {
            continue;
        }
        let name = slashed(path);
        match (syntax::parse(text), role) {
            (Ok(parsed), role) => {
                let file = SourceFile {
                    path: name,
                    text: text.clone(),
                    root: parsed.root,
                    damaged: parsed.damaged,
                };
                if role == Role::Source {
                    sources.push(file);
                } else {
                    tests.push(file);
                }
            }
            (Err(reason), Role::Source) => unread.push((name, reason)),
            (Err(reason), _) => {
                opaque_tests.push((name.clone(), text.clone()));
                unread_tests.push((name, reason));
            }
        }
    }
    for (path, reason) in &workspace.refused {
        if path.starts_with(root) && role(root, path) == Role::Test {
            let name = slashed(path);
            // Empty text: anything might be in it.
            opaque_tests.push((name.clone(), String::new()));
            unread_tests.push((name, reason.clone()));
        }
    }
    let name = package_name(workspace_root, root, &sources);
    let mut index = SourceIndex::build(&name, sources);
    index.add_test_types(&tests);
    index.unread_sources = !unread.is_empty();
    Ok(Package {
        root: root.to_path_buf(),
        index,
        suite: Suite {
            files: tests,
            unread: opaque_tests,
        },
        unread,
        unread_tests,
    })
}

/// `name` from the project file, else the module that `src/` is named after.
fn package_name(workspace: &Path, root: &Path, sources: &[SourceFile]) -> String {
    for file in ["Project.toml", "JuliaProject.toml"] {
        let read =
            crate::analysis::committed_source::read_source_bytes(workspace, &root.join(file));
        let Ok(Some(bytes)) = read else { continue };
        let text = String::from_utf8_lossy(&bytes);
        // Top-level keys only: stop at the first table.
        for line in text
            .lines()
            .map(str::trim)
            .take_while(|line| !line.starts_with('['))
        {
            if let Some((key, value)) = line.split_once('=')
                && key.trim() == "name"
            {
                return value.trim().trim_matches(['"', '\'']).to_string();
            }
        }
    }
    sources
        .iter()
        .find_map(|file| {
            let stem = file.path.rsplit('/').next()?.strip_suffix(".jl")?;
            file.text
                .lines()
                .any(|line| line.trim() == format!("module {stem}"))
                .then(|| stem.to_string())
        })
        .unwrap_or_else(|| "Main".to_string())
}
