use crate::analysis::{AnalysisResult, go_package, language, workspace};
use std::{collections::BTreeSet, path::Path};

/// Source and project inputs the Go snapshot reads, before root-relative exclusions.
fn go_input(path: &Path) -> bool {
    language::is_go_source_path(path)
        || path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(go_package::selection::is_project_file)
}

pub(super) fn excluded_go_input(path: &str) -> bool {
    go_input(Path::new(path))
        && !workspace::path_enters_ignored_dir(path)
        && !super::is_vendored_dependency_path(path)
}

/// Names from the shared status probe. A worktree diff omits untracked and
/// ignored files; a committed diff also omits tracked working-tree edits.
#[derive(Default)]
pub(in crate::analysis) struct GoWorktreePaths(BTreeSet<(u8, String)>);

impl GoWorktreePaths {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn observe(&mut self, status: u8, path: &[u8]) {
        let Ok(name) = std::str::from_utf8(path) else {
            return;
        };
        if name.ends_with('/') {
            return;
        }
        if go_input(Path::new(name)) {
            self.0.insert((status, name.to_owned()));
        }
    }

    pub(super) fn relative_to(&mut self, prefix: &str) {
        self.0 = std::mem::take(&mut self.0)
            .into_iter()
            .filter_map(|(status, path)| {
                let path = path.strip_prefix(prefix)?;
                let excluded = matches!(status, b'!' | b'?');
                (!path.is_empty()
                    && !workspace::path_enters_ignored_dir(path)
                    && !(excluded && super::is_vendored_dependency_path(path)))
                .then(|| (status, path.to_owned()))
            })
            .collect();
    }

    pub(super) fn exclusions(&self) -> impl Iterator<Item = (u8, &str)> {
        self.0
            .iter()
            .filter(|(status, _)| matches!(status, b'!' | b'?'))
            .map(|(status, path)| (*status, path.as_str()))
    }

    pub(in crate::analysis) fn disclose(self, result: &mut AnalysisResult) {
        if self.0.is_empty() {
            return;
        }
        let mut tracked = self
            .0
            .iter()
            .filter(|(status, _)| !matches!(status, b'!' | b'?'));
        let named: Vec<_> = tracked
            .by_ref()
            .take(3)
            .map(|(_, path)| {
                crate::terminal_text::terminal_safe(crate::terminal_text::prose_path_text(path))
            })
            .collect();
        if !named.is_empty() {
            let more = tracked.count();
            let suffix = if more == 0 {
                String::new()
            } else {
                format!(" and {more} more")
            };
            eprintln!(
                "ripr: committed Go analysis excludes working-tree changes to {}{suffix}",
                named.join(", ")
            );
        }
        for (status, path) in self.0 {
            match status {
                b'!' => result.ignored_source_paths.push(path),
                b'?' => {
                    result.uncommitted_source_paths.push(path.clone());
                    result.untracked_source_paths.push(path);
                }
                _ => result.uncommitted_source_paths.push(path),
            }
        }
        for paths in [
            &mut result.uncommitted_source_paths,
            &mut result.untracked_source_paths,
            &mut result.ignored_source_paths,
        ] {
            paths.sort();
            paths.dedup();
        }
    }
}
