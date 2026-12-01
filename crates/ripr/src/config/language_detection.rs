//! Shallow language-marker detection shared by `doctor`, `first-pr` and the
//! Perl preview. Owned by `config` (typed configuration and language
//! detection) so `output` and `app` need not import a CLI adapter (#5193).

use std::path::Path;

use crate::analysis;
use crate::domain::LanguageId;

/// Visit entry-name extensions at the root and one level below it. Read
/// `src` explicitly so it remains visible even if the root cannot be listed.
fn any_shallow_extension(root: &Path, mut matches: impl FnMut(&str) -> bool) -> bool {
    fn in_dir(dir: &Path, visit: &mut impl FnMut(&Path) -> bool) -> bool {
        std::fs::read_dir(dir)
            .is_ok_and(|entries| entries.flatten().any(|entry| visit(&entry.path())))
    }

    let mut visit = |path: &Path| {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(&mut matches)
    };
    let mut incomplete = true;
    if let Ok(entries) = std::fs::read_dir(root) {
        incomplete = false;
        for entry in entries {
            let Ok(entry) = entry else {
                incomplete = true;
                continue;
            };
            let path = entry.path();
            // Entry names (including directories and dangling links) are markers.
            // Follow immediate directory links, but never descend a second level.
            if visit(&path) || (path.is_dir() && in_dir(&path, &mut visit)) {
                return true;
            }
        }
    }
    incomplete && in_dir(&root.join("src"), &mut visit)
}

fn shallow_has_file(root: &Path, name: &str) -> bool {
    root.join(name).exists() || root.join("src").join(name).exists()
}

fn has_typescript_config(root: &Path) -> bool {
    ["package.json", "tsconfig.json", "deno.json", "deno.jsonc"]
        .iter()
        .any(|name| shallow_has_file(root, name))
}

/// Nested Python package roots for a root that no other language claims
/// (#13618). The advisory can ask this independently of language detection.
pub(crate) fn nested_python_packages_unclaimed(root: &Path) -> Vec<std::path::PathBuf> {
    nested_python_packages_if_unclaimed(root, || {
        crate::domain::rust_markers_at(root)
            || has_typescript_config(root)
            || any_shallow_extension(root, analysis::is_ts_js_source_extension)
    })
}

fn nested_python_packages_if_unclaimed(
    root: &Path,
    rust_or_web: impl FnOnce() -> bool,
) -> Vec<std::path::PathBuf> {
    // jsconfig owns a root for this purpose without detecting a language.
    if shallow_has_file(root, "jsconfig.json") || rust_or_web() {
        return Vec::new();
    }
    super::python::nested_python_package_roots(root)
}

/// Detect which languages have concrete file markers in this workspace.
/// Returns detected `LanguageId`s in a stable order (Rust first, then
/// TypeScript, JavaScript, Python, Perl).
pub(crate) fn detect_languages(root: &Path) -> Vec<LanguageId> {
    let mut found = Vec::new();
    let rust = crate::domain::rust_markers_at(root);
    let mut typescript = has_typescript_config(root);
    let mut javascript = false;
    let mut python = ["pyproject.toml", "setup.py", "setup.cfg", "pytest.ini"]
        .iter()
        .any(|name| shallow_has_file(root, name));

    // With both languages known, no extension can change the result. A JS
    // hit alone cannot end the scan because a later TS hit takes precedence.
    if !(typescript && python) {
        any_shallow_extension(root, |extension| {
            match analysis::ts_js_source_kind(extension) {
                Some(analysis::TsJsSourceKind::TypeScript) => typescript = true,
                Some(analysis::TsJsSourceKind::JavaScript) => javascript = true,
                None => python |= extension == "py",
            }
            typescript && python
        });
    }

    if rust {
        found.push(LanguageId::Rust);
    }
    if typescript {
        found.push(LanguageId::TypeScript);
    } else if javascript {
        found.push(LanguageId::JavaScript);
    }
    if python
        || !nested_python_packages_if_unclaimed(root, || rust || typescript || javascript)
            .is_empty()
    {
        found.push(LanguageId::Python);
    }

    // Perl: the same predicate that gates the Perl preview section, so a
    // CPAN layout with modules below `lib/Name/` is detected and a `.t` under
    // `target/` is not.
    if perl_project_detected(root) {
        found.push(LanguageId::Perl);
    }

    found
}

/// Count files with a given extension under the root (recursive). Used by the
/// Perl preview to report real .pm/.pl/.t counts. Campaign 31 item 5: the
/// prior `shallow_has_extension as usize` returned only 0/1, not a real count.
/// Hidden and build/dependency directories that the Perl file walks skip,
/// so vendored or generated files neither inflate counts nor detect Perl.
pub(crate) fn is_skipped_walk_dir(path: &Path) -> bool {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    name.starts_with('.') || matches!(name, "target" | "node_modules" | "blib")
}

/// True for a real directory entry. `DirEntry::file_type` does not follow
/// symlinks, so a `src/loop -> .` link cannot send doctor's walks into an
/// unbounded descent (the other workspace walkers already skip links). An
/// entry whose type cannot be read is not descended. Non-directory entries
/// are counted only when `Path::is_file` holds, so a directory link named
/// `x.pm` is neither descended nor counted as a Perl file.
pub(crate) fn is_walkable_dir(entry: &std::fs::DirEntry) -> bool {
    entry.file_type().is_ok_and(|kind| kind.is_dir())
}

/// True when the workspace has a CPAN build marker or any `.pm`, `.pl` or
/// `.t` file outside skipped directories. One walk that stops at the first
/// hit; `detect_languages` and the Perl preview share this definition.
pub(crate) fn perl_project_detected(root: &Path) -> bool {
    fn any_perl_file(dir: &Path) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let path = entry.path();
            if is_walkable_dir(&entry) {
                !is_skipped_walk_dir(&path) && any_perl_file(&path)
            } else {
                path.is_file()
                    && matches!(
                        path.extension().and_then(|e| e.to_str()),
                        Some("pm" | "pl" | "t")
                    )
            }
        })
    }
    has_perl_project_markers(root) || any_perl_file(root)
}

/// Detect CPAN-style project markers beyond .pm/.pl/.t files: Makefile.PL,
/// Build.PL, cpanfile. These confirm a real CPAN-style project a producer can
/// index.
fn has_perl_project_markers(root: &Path) -> bool {
    ["Makefile.PL", "Build.PL", "cpanfile"]
        .iter()
        .any(|marker| root.join(marker).is_file())
}

#[cfg(test)]
mod nested_python_tests {
    use super::*;

    fn scratch(name: &str, files: &[&str]) -> Result<std::path::PathBuf, String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-13618-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().ok_or("no parent")?)
                .map_err(|err| format!("create dir: {err}"))?;
            std::fs::write(&path, "x = 1\n").map_err(|err| format!("write: {err}"))?;
        }
        Ok(root)
    }

    #[cfg(unix)]
    #[test]
    fn shallow_extensions_follow_one_directory_link_and_match_entry_names() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let external = tempfile::tempdir()?;
        std::fs::create_dir(external.path().join("deep"))?;
        std::fs::write(external.path().join("deep/ignored.ts"), "")?;
        std::fs::write(external.path().join("visible.mjs"), "")?;
        std::os::unix::fs::symlink(external.path(), root.path().join("linked"))?;
        std::os::unix::fs::symlink("missing", root.path().join("dangling.py"))?;
        assert_eq!(
            detect_languages(root.path()),
            [LanguageId::JavaScript, LanguageId::Python]
        );

        std::fs::create_dir(root.path().join("named.ts"))?;
        assert_eq!(
            detect_languages(root.path()),
            [LanguageId::TypeScript, LanguageId::Python]
        );
        Ok(())
    }

    #[test]
    fn nested_package_detects_python_only_when_no_other_language_claims_the_root()
    -> Result<(), String> {
        let mono = scratch("mono", &["services/a/pyproject.toml"])?;
        assert_eq!(detect_languages(&mono), vec![LanguageId::Python]);
        // Negative controls: a PyO3-style Rust root and a TypeScript root with a
        // nested Python package are not Python monorepos.
        let rust = scratch("rust", &["Cargo.toml", "bindings/python/pyproject.toml"])?;
        assert!(!detect_languages(&rust).contains(&LanguageId::Python));
        assert!(nested_python_packages_unclaimed(&rust).is_empty());
        let ts = scratch("ts", &["tsconfig.json", "tools/py/pyproject.toml"])?;
        assert!(!detect_languages(&ts).contains(&LanguageId::Python));
        let js = scratch("js", &["jsconfig.json", "tools/py/pyproject.toml"])?;
        assert!(detect_languages(&js).is_empty());
        assert!(nested_python_packages_unclaimed(&js).is_empty());
        for root in [mono, rust, ts, js] {
            std::fs::remove_dir_all(&root).map_err(|err| format!("remove: {err}"))?;
        }
        Ok(())
    }
}
