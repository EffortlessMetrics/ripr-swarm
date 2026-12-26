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

/// Whether nothing the repository keeps answers a relative-import join
/// (`joined`, or a `<module>.<ext>` file): nothing exists there, or every
/// entry is an ignored emitted file, which reads as absent. A symlink or a
/// tracked or unignored file wins. A directory answers only when no file does
/// and through its `index`, as Node resolves it, so it is read the same way;
/// one with no `index`, or whose `package.json` names a `main`, wins.
pub(super) fn join_is_free_or_ignored_emit(root: &Path, joined: &str, module: &str) -> bool {
    let present = |stem: &str| -> Vec<String> {
        MODULE_EXTENSIONS
            .iter()
            .map(|extension| format!("{stem}.{extension}"))
            .filter(|path| std::fs::symlink_metadata(root.join(path)).is_ok())
            .collect()
    };
    let mut files = if module.is_empty() {
        Vec::new()
    } else {
        present(module)
    };
    let directory = match std::fs::symlink_metadata(root.join(joined)) {
        Err(_) => false,
        Ok(metadata) if metadata.file_type().is_dir() => true,
        Ok(_) => {
            files.push(joined.to_string());
            false
        }
    };
    if directory && files.is_empty() {
        let manifest = root.join(joined).join("package.json");
        if std::fs::symlink_metadata(&manifest).is_ok()
            && super::bounded_read::read_config_capped(root, &manifest)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .is_none_or(|manifest| manifest.get("main").is_some())
        {
            return false;
        }
        files = present(&format!("{joined}/index"));
        if files.is_empty() {
            return false;
        }
    }
    files.iter().all(|path| is_ignored_emitted_file(root, path))
}

fn is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_file())
}
