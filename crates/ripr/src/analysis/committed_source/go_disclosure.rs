use crate::analysis::{AnalysisResult, go_package, language, workspace};
use std::{collections::BTreeSet, path::Path};

/// Names from the shared status probe. Go source bytes come from Git objects.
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
        let path = Path::new(name);
        if language::is_go_source_path(path)
            || path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(go_package::selection::is_project_file)
        {
            self.0.insert((status, name.to_owned()));
        }
    }

    pub(super) fn relative_to(&mut self, prefix: &str) {
        self.0 = std::mem::take(&mut self.0)
            .into_iter()
            .filter_map(|(status, path)| {
                let path = path.strip_prefix(prefix)?;
                (!path.is_empty() && !workspace::path_enters_ignored_dir(path))
                    .then(|| (status, path.to_owned()))
            })
            .collect();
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
