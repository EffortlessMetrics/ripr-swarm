//! Gitignored build output at a source-redirect join (#17559).
//!
//! The tsconfig `outDir`/`rootDir` redirect (#4551) and the package
//! build-entry relation map an import of build output back to its source
//! only while nothing exists at the import target: any entry there wins and
//! keeps the lexical module (#4800 review), because a real file there may be
//! hand-written JavaScript rather than `tsc` output. After a build
//! (`npm run build`, a `pretest: tsc`), the emitted file exists, so the
//! redirect silently stopped applying in the state a developer usually runs
//! `ripr check` in.
//!
//! An emitted file the repository both leaves untracked and ignores is build
//! output nobody committed: it is read as absent. A tracked file keeps
//! winning. When the repository cannot answer (no repository, the tool
//! unavailable) the file keeps winning, as before.

use std::path::Path;

/// The supported module extensions `file_module_exists` probes.
const MODULE_EXTENSIONS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// Whether the root-relative `/`-separated `path` is an untracked,
/// gitignored regular file. Read once per analysis run (one `git status`,
/// one `ls-files`), never per import.
pub(super) fn is_ignored_emitted_file(root: &Path, path: &str) -> bool {
    is_regular_file(&root.join(path))
        && super::related_tests::run_cached_ignored_untracked(root, || {
            crate::analysis::committed_source::ignored_untracked_paths(root)
                .map(std::sync::Arc::new)
        })
        .is_some_and(|ignored| ignored.contains(path))
}

/// Whether something exists at a relative-import join (`joined` or a
/// `<module>.<ext>` file) and every such entry is an ignored emitted file, so
/// the outDir redirect may read the join as absent. A directory, a symlink or
/// a tracked or unignored file still wins.
pub(super) fn join_holds_only_ignored_emit(root: &Path, joined: &str, module: &str) -> bool {
    let candidates = std::iter::once(joined.to_string()).chain(
        (!module.is_empty())
            .then(|| {
                MODULE_EXTENSIONS
                    .iter()
                    .map(move |extension| format!("{module}.{extension}"))
            })
            .into_iter()
            .flatten(),
    );
    let mut present = candidates
        .filter(|path| std::fs::symlink_metadata(root.join(path)).is_ok())
        .peekable();
    present.peek().is_some() && present.all(|path| is_ignored_emitted_file(root, &path))
}

fn is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
}
