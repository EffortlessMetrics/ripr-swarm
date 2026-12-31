//! Rust files that no Cargo target can compile (#8999).
//!
//! A corpus or benchmark haystack such as `benchmarks/haystacks/code/rust-library.rs`
//! is ordinary Rust text that lives outside `src/`, `tests/`, `benches/` and
//! `examples/`. Cargo only compiles a file that is a target root, a `mod`
//! child of one, or `include!`d into one. A `#[test]` in such a file never
//! runs, so crediting it as a related test is a wrong promotion, and a
//! parser refusal of the file is not a gap in any test evidence.
//!
//! This module only decides which indexed files are *positively* never
//! compiled. Every doubt leaves the file alone: a literal mention of its file
//! name anywhere in a Rust source or Cargo manifest (a `#[path]`,
//! `include!`, `[[bench]] path`, `build =`), a `mod <stem>` declaration
//! anywhere, a macro that builds `mod` or `include!` operands, an unreadable
//! manifest, or a package whose crate root is not indexed.

use super::{model::RustIndex, role_composition::may_build_mount_operands};
use crate::analysis::committed_source::absent_at_head;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

/// Directories Cargo autodiscovers or the module tree owns. A file below one
/// of them is never a stray: it is a target, a module child, or a helper whose
/// parent the module pass already resolves.
const TARGET_DIRS: &[&str] = &["src", "tests", "benches", "examples"];

/// True when `relative` (a path below its package directory) lies in a
/// directory Cargo never autodiscovers a target from. Root-level files stay
/// out: `build.rs` is the build-script root.
pub(super) fn is_stray_shape(relative: &Path) -> bool {
    let mut components = relative.components();
    let first = match components.next() {
        Some(Component::Normal(name)) => name.to_str(),
        _ => return false,
    };
    let Some(first) = first else {
        return false;
    };
    let rest = components.as_path();
    !TARGET_DIRS.contains(&first)
        && rest.components().count() >= 1
        && relative
            .extension()
            .is_some_and(|extension| extension == "rs")
}

/// The subset of `candidates` (each an unlinked, non-root file of the package
/// whose directory it is paired with) that no Cargo target can compile.
///
/// Returns nothing when any manifest cannot be read.
pub(super) fn never_compiled(
    index: &RustIndex,
    workspace_root: &Path,
    manifest_dirs: &BTreeSet<PathBuf>,
    candidates: &[(PathBuf, PathBuf)],
) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    if candidates.is_empty() {
        return out;
    }
    // Names compare ASCII-case-insensitively: a case-insensitive filesystem
    // resolves `#[path]` operands that differ from the file only in case.
    let candidate_names: BTreeSet<String> = candidates
        .iter()
        .filter_map(|(file, _)| file.file_name().and_then(|name| name.to_str()))
        .map(str::to_ascii_lowercase)
        .collect();
    let mut referenced_names: BTreeSet<String> = BTreeSet::new();
    let mut declared_modules: BTreeSet<String> = BTreeSet::new();
    let mut uncertain_source = None;
    for (path, facts) in index.files().iter() {
        let source: &str = &facts.source;
        if (spells_a_path_with_escapes(source) || may_build_mount_operands(source))
            && uncertain_source.replace(path).is_some()
        {
            // At least one source other than each candidate could mount it.
            return out;
        }
        collect_referenced_file_names(
            &source.to_ascii_lowercase(),
            &candidate_names,
            &mut referenced_names,
        );
        collect_declared_modules(source, &mut declared_modules);
    }
    // A virtual workspace can govern the package from an intermediate
    // directory that owns no indexed Rust files.
    let mut dirs = manifest_dirs.clone();
    dirs.insert(PathBuf::new());
    for (_, package) in candidates {
        dirs.extend(package.ancestors().map(Path::to_path_buf));
    }
    let mut manifests = BTreeMap::new();
    for dir in dirs {
        let path = workspace_root.join(&dir).join("Cargo.toml");
        match crate::bounded_input::read_metadata_toml(&path) {
            Ok(text) => {
                let Ok(manifest) = toml::from_str::<toml::Value>(&text) else {
                    return BTreeSet::new();
                };
                if spells_a_path_with_escapes(&text)
                    || manifest
                        .get("package")
                        .and_then(|package| package.get("workspace"))
                        .is_some()
                {
                    return BTreeSet::new();
                }
                collect_referenced_file_names(
                    &text.to_ascii_lowercase(),
                    &candidate_names,
                    &mut referenced_names,
                );
                manifests.insert(dir, manifest);
            }
            // An optional ancestor can have no manifest. Any other read
            // failure leaves its Cargo scope uncertain.
            Err(error)
                if !manifest_dirs.contains(&dir)
                    && error.kind() == std::io::ErrorKind::NotFound
                    && (absent_at_head(&path)
                        || std::fs::symlink_metadata(&path)
                            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)) => {}
            Err(_) => return BTreeSet::new(),
        }
    }
    // A package's build script is a crate root whose name the manifest may
    // not repeat; its text is already among the indexed sources.
    for (file, _) in candidates {
        // A candidate's own unresolved operand cannot be a route into it.
        // An uncertain operand in any other source still keeps it.
        if uncertain_source.is_some_and(|source| source != file) {
            continue;
        }
        let Some(name) = file.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        // A `mod.rs` is named by its directory's declaration, which a text scan
        // cannot tie to the file: keep it.
        if name == "mod.rs" {
            continue;
        }
        let stem = file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        if !referenced_names.contains(&name.to_ascii_lowercase())
            && !declared_modules.contains(&stem.to_ascii_lowercase())
        {
            out.insert(file.clone());
        }
    }
    if !out.is_empty()
        && !cargo_scope_is_covered(index, workspace_root, &manifests, candidates, &out)
    {
        out.clear();
    }
    out
}

fn cargo_scope_is_covered(
    index: &RustIndex,
    analysis_root: &Path,
    manifests: &BTreeMap<PathBuf, toml::Value>,
    candidates: &[(PathBuf, PathBuf)],
    outside: &BTreeSet<PathBuf>,
) -> bool {
    use crate::analysis::workspace::{
        covered_rust_source_manifest_dirs, explicit_target_roots_are_covered,
        standalone_packages_have_no_source_aliases,
    };

    let mut packages = BTreeSet::new();
    let mut workspaces = BTreeSet::new();
    for (file, package) in candidates {
        if !outside.contains(file) {
            continue;
        }
        packages.insert(package.clone());
        if let Some(workspace) = package.ancestors().find(|ancestor| {
            manifests
                .get(*ancestor)
                .is_some_and(|manifest| manifest.get("workspace").is_some())
        }) {
            workspaces.insert(workspace.to_path_buf());
        }
    }
    let indexed = |path: &Path| index.files().get(path).is_some();
    if workspaces.is_empty() {
        if !standalone_packages_have_no_source_aliases(analysis_root, &packages) {
            return false;
        }
    } else {
        if !workspaces.iter().all(|dir| {
            manifests
                .get(dir)
                .and_then(|manifest| manifest.get("workspace"))
                .is_some_and(|workspace| {
                    workspace.is_table()
                        && workspace.get("members").is_none_or(local_member_patterns)
                })
        }) {
            return false;
        }
        // Sibling mounts need no Cargo dependency edge. Reuse the bounded
        // path inventory once and require each listed manifest to have been
        // examined, even for a member with no indexed Rust sources.
        let Some(dirs) = covered_rust_source_manifest_dirs(analysis_root, &workspaces, indexed)
        else {
            return false;
        };
        packages.extend(dirs);
    }
    packages.iter().all(|dir| {
        manifests.get(dir).is_some_and(|manifest| {
            explicit_target_roots_are_covered(manifest, dir, analysis_root, indexed)
        })
    })
}

/// The indexed-member inventory handles literals and a trailing `/*`.
/// Other patterns, external paths and Cargo's skipped output directories
/// cannot support a negative reachability verdict here.
fn local_member_patterns(members: &toml::Value) -> bool {
    members.as_array().is_some_and(|members| {
        members.iter().all(|member| {
            member.as_str().is_some_and(|member| {
                let member = member.trim_end_matches('/');
                let directory = member.strip_suffix("/*").unwrap_or(member);
                !directory.is_empty()
                    && !directory.contains(['*', '?', '['])
                    && Path::new(directory).components().all(|component| {
                        matches!(component, Component::CurDir | Component::Normal(_))
                            && component.as_os_str() != "target"
                    })
            })
        })
    })
}

/// Whether some indexed source may compile `file`, which no module edge
/// reaches and which holds no `#[test]` ripr credits (#23286). It does when `file`
/// has the name or place of a Cargo target, when a source declares a module of
/// its name anywhere, a macro body included, or when one spells that name while
/// a macro of the workspace builds declarations from its arguments.
pub(in crate::analysis) fn may_be_compiled_unseen(index: &RustIndex, file: &Path) -> bool {
    let Some((name, stem)) = file
        .file_name()
        .and_then(|name| name.to_str())
        .zip(file.file_stem().and_then(|stem| stem.to_str()))
    else {
        return true;
    };
    let beside_targets = file
        .parent()
        .and_then(Path::file_name)
        .and_then(|directory| directory.to_str())
        .is_some_and(|directory| ["tests", "benches", "examples", "bin"].contains(&directory));
    if beside_targets || ["mod.rs", "main.rs", "lib.rs", "build.rs"].contains(&name) {
        return true;
    }
    let stem = stem.to_ascii_lowercase();
    // A macro that names the directory may be called from anywhere (#23307).
    let joined = index.files().iter().any(|(path, facts)| {
        path != file
            && may_build_mount_operands(&facts.source)
            && names_directory(&facts.source.to_ascii_lowercase(), file.parent())
    });
    let mut spelled = false;
    for (path, facts) in index.files().iter() {
        let source: &str = &facts.source;
        if path == file {
            continue;
        }
        let source_text = source.to_ascii_lowercase();
        let beside = joined || may_declare_modules_in(path, &source_text, file.parent());
        if !spells_a_module_file(&source_text, &stem, beside) {
            continue;
        }
        spelled = true;
        let mut declared = BTreeSet::new();
        collect_declared_modules(source, &mut declared);
        if declared.contains(&stem) {
            return true;
        }
    }
    spelled
        && index
            .files()
            .iter()
            .any(|(_, facts)| may_build_mount_operands(&facts.source))
}

/// Whether a `mod name;` that a macro builds in `path` may load a file of
/// `directory`: `path` lies there, is `directory.rs`, or spells the last name
/// of `directory` in its lower-case `source`, for a module inside another.
fn may_declare_modules_in(path: &Path, source: &str, directory: Option<&Path>) -> bool {
    let Some(directory) = directory else {
        return true;
    };
    path.parent() == Some(directory)
        || path.with_extension("") == directory
        || names_directory(source, Some(directory))
}

/// Whether the lower-case `source` holds the last name of `directory` as a
/// word. `true` when there is no such name to look for.
fn names_directory(source: &str, directory: Option<&Path>) -> bool {
    directory
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .is_none_or(|name| whole_words(source, &name.to_ascii_lowercase()).count() > 0)
}

/// Each place in `source` where `word` stands, with no letter, digit or
/// underscore on either side.
fn whole_words<'a>(source: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let part_of_a_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    source
        .match_indices(word)
        .map(|(at, _)| at)
        .filter(move |&at| {
            !source[..at].ends_with(part_of_a_word)
                && !source[at + word.len()..].starts_with(part_of_a_word)
        })
}

/// Whether `source` holds `stem`, both in lower case, in a way that may name
/// the module file `stem.rs`: before `.rs`, at the end of a string that names a
/// path, or, when `beside` says that what is declared there may lie in the
/// file's directory, as a word of its own. A `crate::` spells no
/// `ui-tests/crate.rs`, and an `#[ignore]` or `"ignore"` elsewhere no
/// `ui-tests/ignore.rs` (#23307).
fn spells_a_module_file(source: &str, stem: &str, beside: bool) -> bool {
    let keyword = ["crate", "self", "super"].contains(&stem);
    whole_words(source, stem).any(|at| {
        let after = &source[at + stem.len()..];
        let ends_a_path = after.starts_with('"') && source[..at].ends_with(['/', '\\']);
        // `no-case.rs` and `no.case.rs` are other files.
        let whole_name = !source[..at].ends_with(['-', '.']);
        after.starts_with(".rs") && whole_name || !keyword && (beside || ends_a_path)
    })
}

/// `source` with every block and line comment replaced by one space; block
/// comments nest as in Rust. Strings are not tracked, so callers also scan the
/// raw text and a stripped scan only ever adds names.
fn without_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find('/') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if tail.starts_with("/*") {
            out.push(' ');
            let mut depth = 0usize;
            let mut end = tail.len();
            let bytes = tail.as_bytes();
            let mut i = 0;
            while i + 1 < bytes.len() {
                if &bytes[i..i + 2] == b"/*" {
                    depth += 1;
                    i += 2;
                } else if &bytes[i..i + 2] == b"*/" {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        end = i;
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            rest = &tail[end..];
        } else if tail.starts_with("//") {
            out.push(' ');
            rest = tail.find('\n').map_or("", |end| &tail[end..]);
        } else {
            out.push('/');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Records each candidate file name that `text` mentions anywhere, including
/// inside a longer path, a string with spaces or punctuation, or a comment:
/// a bare substring match only ever adds doubt.
fn collect_referenced_file_names(
    text: &str,
    candidate_names: &BTreeSet<String>,
    out: &mut BTreeSet<String>,
) {
    for name in candidate_names {
        if text.contains(name.as_str()) {
            out.insert(name.clone());
        }
    }
}

/// True when a `path` attribute or key, or an `include!`, is followed by a
/// backslash before its operand closes (an escape such as `\x2e`, `\u{72}`,
/// a line continuation or a Windows separator), so the operand could spell a
/// name the substring scan cannot match.
pub(super) fn spells_a_path_with_escapes(text: &str) -> bool {
    ["path", "include!"].iter().any(|key| {
        text.match_indices(key).any(|(at, _)| {
            let window = &text[at..];
            let end = window
                .char_indices()
                .find(|&(index, ch)| index > 300 || ch == ']' || ch == ')')
                .map_or(window.len(), |(index, _)| index);
            window[..end].contains('\\')
        })
    })
}

/// Every identifier following a `mod` keyword, in any position. Comments and
/// strings count too: this only ever adds doubt.
pub(super) fn collect_declared_modules(source: &str, out: &mut BTreeSet<String>) {
    collect_modules_in(source, out);
    collect_modules_in(&without_comments(source), out);
}

fn collect_modules_in(source: &str, out: &mut BTreeSet<String>) {
    for (at, _) in source.match_indices("mod") {
        let before = source[..at].chars().next_back();
        if before.is_some_and(|ch| ch.is_alphanumeric() || ch == '_') {
            continue;
        }
        if !source[at + 3..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_whitespace() || ch == '/')
        {
            continue;
        }
        let after = source[at + 3..].trim_start();
        let after = after.strip_prefix("r#").unwrap_or(after);
        let name: String = after
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect();
        if !name.is_empty() {
            out.insert(name.to_ascii_lowercase());
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod index_tests;
