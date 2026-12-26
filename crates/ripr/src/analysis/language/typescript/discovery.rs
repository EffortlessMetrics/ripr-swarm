//! Workspace discovery for the TypeScript preview adapter.

use super::*;
use rayon::prelude::*;

const TEST_FILE_STEM_SUFFIXES: &[&str] =
    &[".test", "-test", "_test", ".spec", ".test-d", ".spec-d"];
const TEST_DIRECTORY_NAMES: &[&str] = &["test", "tests", "__tests__"];
// Every source extension routed to this adapter (router.rs), so Cypress
// `*.cy.<ext>` classification stays bounded to real adapter source surface.
const CYPRESS_SOURCE_EXTENSIONS: &[&str] = &["ts", "tsx", "js", "jsx", "mts", "cts", "mjs", "cjs"];
const JASMINE_SPEC_DIRECTORY_NAMES: &[&str] = &["spec"];

/// Whether a path is a test file by convention.
///
/// The adapter recognizes four bounded convention families:
///
/// 1. Jest/Vitest-style `*.test.*` and `*.spec.*` files, plus tsd/vitest
///    type-test `*.test-d.*` and `*.spec-d.*` stems, across every
///    TypeScript/JavaScript source extension routed to this adapter
///    (.ts/.tsx/.js/.jsx/.mts/.cts/.mjs/.cjs). Exact suffixes only: a plain
///    `*.d.ts` declaration and a production name like `foo.test-data.ts`
///    stay non-test.
/// 2. Node-style names: `test.*`, `test-*`, `*-test.*`, and `*_test.*`.
/// 3. Cypress `*.cy.{ts,tsx,js,jsx,mts,cts,mjs,cjs}` files.
/// 4. Source files under exact `test`, `tests`, or `__tests__` directory
///    components, plus Jasmine-style `spec/**/[sS]pec.*` paths.
///
/// Directory matching is component-based, not substring-based, so
/// `src/latest/foo.ts`, `test-utils/foo.ts`, and `src/contest.ts` remain
/// production paths. The language router is checked before any naming or
/// directory convention, preventing discovery policy from drifting beyond the
/// adapter's real source surface. Test extraction remains fail-closed: a
/// recognized path contributes test evidence only when parsing finds supported
/// `test()` / `it()` / `describe()` call shapes.
///
/// The exact test-directory rule retains the controlled ky dogfood case:
/// `test/body-size.ts` directly exercised a changed owner but was invisible
/// before directory classification, producing a false `no_static_path`.
pub(crate) fn is_test_file(path: &Path) -> bool {
    is_typescript_or_javascript_source(path)
        && (has_test_file_stem(path) || has_test_directory_component(path))
}

/// Whether a path is a test file only by its name: the stem matches a test
/// convention and no directory component does (#17556). A runner config can
/// say such a file is production code (`src/scripts/test.js`).
pub(crate) fn is_name_only_test_file(path: &Path) -> bool {
    is_typescript_or_javascript_source(path)
        && has_test_file_stem(path)
        && !has_test_directory_component(path)
}

/// `true` for a TypeScript declaration file (`.d.ts`, `.d.mts`, `.d.cts`):
/// type-only, erased at compile time, so its changes carry no runtime
/// behavior.
pub(crate) fn is_typescript_declaration_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            [".d.ts", ".d.mts", ".d.cts"]
                .iter()
                .any(|s| name.ends_with(s))
        })
}

fn is_typescript_or_javascript_source(path: &Path) -> bool {
    let adapter = TypeScriptAdapter;
    adapter.accepts_path(path)
}

fn has_extension_in(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extensions.contains(&extension))
}

fn has_test_file_stem(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };

    stem == "test"
        || stem
            .strip_prefix("test-")
            .is_some_and(|remainder| !remainder.is_empty())
        || TEST_FILE_STEM_SUFFIXES
            .iter()
            .any(|suffix| stem.ends_with(suffix))
        || (stem.ends_with(".cy") && has_extension_in(path, CYPRESS_SOURCE_EXTENSIONS))
        || has_jasmine_spec_stem(path, stem)
}

fn has_jasmine_spec_stem(path: &Path, stem: &str) -> bool {
    (stem.ends_with("Spec") || stem.ends_with("spec"))
        && has_directory_component(path, JASMINE_SPEC_DIRECTORY_NAMES)
}

fn has_test_directory_component(path: &Path) -> bool {
    has_directory_component(path, TEST_DIRECTORY_NAMES)
}

fn has_directory_component(path: &Path, names: &[&str]) -> bool {
    path.components().any(|component| {
        component
            .as_os_str()
            .to_str()
            .is_some_and(|name| names.contains(&name))
    })
}

// Directory prune authority for the workspace walk: the shared path helper
// owned by `config::typescript` (`is_detectable_excluded_typescript_path`,
// covering `TYPESCRIPT_EXCLUDED_DIRS` plus path-shaped reference-output
// trees), shared with the diff loop's pre-count refusal (#3743, #11984
// item 2). The walk must prune exactly the trees the diff loop refuses,
// otherwise the denominator counts files no facts can back, or facts exist
// for files the denominator hides. `*.generated.*` files are additionally
// skipped at the file level below.

/// Env override for [`DEFAULT_TS_MAX_WORKSPACE_FILES`].
pub(crate) const TS_MAX_WORKSPACE_FILES_ENV: &str = "RIPR_TS_MAX_WORKSPACE_FILES";
/// Default ceiling on candidate TS/JS source files during workspace
/// discovery (routed extensions minus the generated-name family). Directories,
/// assets, and `*.generated.*` files do not consume this budget. A separate
/// total-entry backstop still terminates huge trees: the default 20_000
/// candidates imply a 100_000-entry walk before the walk gives up.
const DEFAULT_TS_MAX_WORKSPACE_FILES: usize = 20_000;
/// Multiplier for the total-entry walk backstop relative to the candidate
/// source-file limit. Default `20_000 × 5 = 100_000` directory entries.
/// A huge asset tree still terminates even when few (or no) TypeScript/JavaScript
/// sources exist. 5× (not 10×) is the largest integer that still trips the
/// #11767 producer fixture (`RIPR_TS_MAX_WORKSPACE_FILES=3`, one `.ts` file
/// plus a dozen `docs/*.txt`) via this backstop after candidate-only counting.
const TS_WORKSPACE_TOTAL_ENTRY_BACKSTOP_MULTIPLIER: usize = 5;

/// Total directory-entry backstop for a candidate-source `limit`
/// (`limit × 5`). Disclosure text names it beside the limit because the single
/// `truncated` flag cannot say which bound tripped.
pub(crate) fn ts_workspace_entry_backstop(limit: usize) -> usize {
    limit.saturating_mul(TS_WORKSPACE_TOTAL_ENTRY_BACKSTOP_MULTIPLIER)
}

#[cfg(test)]
thread_local! {
    /// Directory entries seen by the last [`visit_workspace_with_handwritten`]
    /// on this thread, including the entry that tripped a cap.
    static LAST_WALK_TOTAL_ENTRIES: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Parse a positive workspace file-count limit, failing closed to the error
/// string on invalid input (mirrors `rust/mod.rs::positive_limit_from_env`).
pub(crate) fn ts_workspace_file_limit_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    match value {
        Ok(raw) => {
            let parsed = raw.trim().parse::<usize>().map_err(|err| {
                format!("{TS_MAX_WORKSPACE_FILES_ENV} must be a positive integer: {err}; set it to a whole number above zero, or unset it to use the default")
            })?;
            if parsed == 0 {
                return Err(format!(
                    "{TS_MAX_WORKSPACE_FILES_ENV} must be a positive integer; set it to a whole number above zero, or unset it to use the default"
                ));
            }
            Ok(parsed)
        }
        Err(std::env::VarError::NotPresent) => Ok(DEFAULT_TS_MAX_WORKSPACE_FILES),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!(
            "{TS_MAX_WORKSPACE_FILES_ENV} must be a positive integer; set it to a whole number above zero, or unset it to use the default"
        )),
    }
}

/// Resolved candidate-source limit, failing closed to the default so a
/// malformed operator override cannot abort analysis.
pub(crate) fn ts_workspace_file_limit() -> usize {
    ts_workspace_file_limit_from_env(std::env::var(TS_MAX_WORKSPACE_FILES_ENV))
        .unwrap_or(DEFAULT_TS_MAX_WORKSPACE_FILES)
}

/// Workspace file discovery result: the accepted source files plus whether
/// the candidate-source cap or the total-entry backstop tripped (making
/// `files` a partial set), and how many symlink/junction entries were seen
/// but deliberately not followed (#4104-D: the count feeds a disclosure so
/// link-hidden tests are not silently invisible). `unlisted_entries` counts
/// directories the walk could not list and entries it could not read or
/// type (#18940): the walk passes over them, so a claim that no source
/// holds something must stay off when any exist. `skipped_test_places` is true
/// when the walk passed over a place that may hold the project's own tests by
/// rule: a folder named like build output or vendored code, a file
/// `excluded_file_patterns` names, or a test file with a generated name.
pub(crate) struct WorkspaceScan {
    pub(crate) files: Vec<PathBuf>,
    pub(crate) truncated: bool,
    pub(crate) skipped_links: usize,
    pub(crate) unlisted_entries: usize,
    pub(crate) skipped_test_places: bool,
}

/// Excluded folders a tool writes and names; none holds the project's tests.
/// `target` is among them because ripr writes its own output there.
const TOOL_OWNED_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".ripr",
    ".direnv",
    ".next",
    ".cache",
    "__snapshots__",
];

/// The workspace scan with the `[languages.typescript] handwritten_files`
/// declarations (#7386): directories are still pruned at the excluded-name
/// boundary, except an ancestor of a declared hand-written file, which stays
/// reachable so the declared file is read and indexed.
pub(crate) fn collect_workspace_typescript_files_with_handwritten(
    root: &Path,
    handwritten: &[String],
    excluded_file_patterns: &[String],
) -> WorkspaceScan {
    let max_entries = ts_workspace_file_limit_from_env(std::env::var(TS_MAX_WORKSPACE_FILES_ENV))
        .unwrap_or(DEFAULT_TS_MAX_WORKSPACE_FILES);
    visit_workspace_with_handwritten(root, max_entries, handwritten, excluded_file_patterns)
}

/// `true` when `path` is a component file whose `<script>` block can call a
/// TypeScript function (`.vue`, `.svelte`, `.astro`); the workspace scan never
/// reads these.
fn is_component_source_path(path: &str) -> bool {
    let lowered = path.to_ascii_lowercase();
    [".vue", ".svelte", ".astro"]
        .iter()
        .any(|extension| lowered.ends_with(extension))
}

/// `true` when the workspace holds a component file (see
/// [`is_component_source_path`]) the TS/JS scan cannot read, or when this
/// bounded walk cannot tell: a directory it cannot list, or more entries than
/// the same total-entry backstop the source walk uses. It prunes the same
/// directory names, never follows links, and reads no file.
pub(crate) fn workspace_may_hold_component_sources(root: &Path) -> bool {
    let max_entries = ts_workspace_file_limit_from_env(std::env::var(TS_MAX_WORKSPACE_FILES_ENV))
        .unwrap_or(DEFAULT_TS_MAX_WORKSPACE_FILES);
    let max_total_entries = ts_workspace_entry_backstop(max_entries);
    let mut total_entries = 0usize;
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return true;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return true;
            };
            total_entries += 1;
            if total_entries > max_total_entries {
                return true;
            }
            let path = entry.path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if is_typescript_dir_pruned_from_discovery(name) {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                return true;
            };
            if file_type.is_symlink() {
                // A linked directory is not followed; a linked component
                // file still counts.
                if is_component_source_path(name) {
                    return true;
                }
                continue;
            }
            if file_type.is_dir() {
                stack.push(path);
            } else if is_component_source_path(name) {
                return true;
            }
        }
    }
    false
}

/// Whether `path` is a TS/JS source the walker admits: a routed extension,
/// minus `*.generated.*` (and the same generated-name family the walk
/// already refuses). Directories, assets, and other non-source entries are
/// not candidates and do not consume [`TS_MAX_WORKSPACE_FILES_ENV`].
fn is_candidate_workspace_source(path: &Path) -> bool {
    TypeScriptAdapter.accepts_path(path) && !is_detectable_generated_typescript_path(path)
}

/// Iterative workspace walk without changed-directory preferences.
///
/// Recursion was replaced by a loop so pathologically deep directory trees
/// cannot overflow the call stack (a hard abort). Only candidate TS/JS source
/// files count against `max_entries` (#11984). Every directory entry still
/// counts against a larger total-entry backstop (`5× max_entries`) so a huge
/// asset tree terminates. Exceeding either cap stops the walk and reports
/// `truncated: true` so the adapter can disclose the bound instead of
/// silently analyzing a partial workspace.
pub(crate) fn visit_workspace_with_handwritten(
    root: &Path,
    max_entries: usize,
    handwritten: &[String],
    excluded_file_patterns: &[String],
) -> WorkspaceScan {
    visit_workspace_with_changed_paths(root, max_entries, handwritten, excluded_file_patterns, &[])
}

/// Prefer ancestors of changed files, then immediate child directories of their
/// containing directories. No preference allows additional entries past a cap.
pub(crate) fn visit_workspace_with_changed_paths(
    root: &Path,
    max_entries: usize,
    handwritten: &[String],
    excluded_file_patterns: &[String],
    changed_paths: &[&Path],
) -> WorkspaceScan {
    // Only reorder directories admitted by the ordinary walk. Opening a
    // changed path directly could bypass a pruned directory or follow a link.
    let changed_parents: std::collections::HashSet<&Path> = changed_paths
        .iter()
        .filter_map(|path| path.parent())
        .filter(|parent| !parent.as_os_str().is_empty())
        .collect();
    let ancestors: std::collections::HashSet<&Path> = changed_parents
        .iter()
        .flat_map(|parent| parent.ancestors())
        .collect();
    let max_total_entries = ts_workspace_entry_backstop(max_entries);
    let mut out = Vec::new();
    let mut candidates = 0usize;
    let mut total_entries = 0usize;
    let mut truncated = false;
    let mut skipped_links = 0usize;
    let mut unlisted_entries = 0usize;
    let mut skipped_test_places = false;
    let mut alias_links: Vec<PathBuf> = Vec::new();
    let mut preferred = std::collections::BinaryHeap::from([(true, root.to_path_buf())]);
    let mut ordinary = Vec::new();
    let mut ordinary_order_restored = changed_parents.is_empty();
    while let Some(dir) = preferred.pop().map(|(_, dir)| dir).or_else(|| {
        // Preferred ancestors can each leave unrelated siblings waiting.
        // Restore normal descending-path DFS once, then keep its LIFO stack.
        if !ordinary_order_restored {
            ordinary.sort_unstable();
            ordinary_order_restored = true;
        }
        ordinary.pop()
    }) {
        // A direct child of the containing directory can hold adjacent tests or
        // modules. Visit those children after all changed paths, one level only.
        let is_changed_parent = !ordinary_order_restored
            && dir
                .strip_prefix(root)
                .is_ok_and(|p| changed_parents.contains(p));
        let Ok(entries) = std::fs::read_dir(&dir) else {
            unlisted_entries += 1;
            continue;
        };
        // Files within a directory retain their sorted-name order.
        // Enumeration is bounded before sorting: at most one entry past the
        // remaining backstop budget is collected, so one huge directory
        // cannot exhaust memory before the backstop reports truncation.
        let remaining = max_total_entries.saturating_sub(total_entries);
        let mut dir_entries: Vec<_> = entries
            .filter_map(|entry| match entry {
                Ok(entry) => Some(entry),
                Err(_) => {
                    unlisted_entries += 1;
                    None
                }
            })
            .take(remaining.saturating_add(1))
            .collect();
        dir_entries.sort_by_key(|entry| entry.file_name());
        let mut stop = false;
        for entry in dir_entries {
            total_entries += 1;
            if total_entries > max_total_entries {
                truncated = true;
                stop = true;
                break;
            }
            let path = entry.path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            let relative = path.strip_prefix(root).unwrap_or(&path);
            // `*.generated.*` files are additionally skipped at the file level
            // below. A declared hand-written file keeps an excluded-name
            // ancestor reachable instead (#7386).
            if is_typescript_dir_pruned_from_discovery(name)
                && !crate::config::declared_typescript_handwritten_under(handwritten, relative)
            {
                // A file under such a name (`build`) is a script, not a folder.
                skipped_test_places |= !TOOL_OWNED_DIRS.contains(&name) && path.is_dir();
                continue;
            }
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => {
                    unlisted_entries += 1;
                    continue;
                }
            };
            if file_type.is_symlink() {
                // Symlinks and NTFS junctions are NOT followed (fail-closed:
                // following them risks cycles and outside-root reads), but
                // the skip is counted so the adapter can disclose that
                // link-hidden tests/sources were not seen (#4104-D). A link
                // that is itself a regular file under a name the adapter
                // would never index (a docs `0.index.md -> README.md`) hides
                // no test or source: the walk indexes by the entry's own
                // path, so it is skipped without a disclosure. Anything
                // else (a directory, a source-named link, a dangling or
                // unreadable target) stays counted.
                match classify_symlink(&path, root) {
                    LinkKind::Harmless => {}
                    LinkKind::DirectoryAlias => {
                        alias_links.push(path.strip_prefix(root).unwrap_or(&path).to_path_buf());
                    }
                    LinkKind::MayHideSources => skipped_links += 1,
                }
                continue;
            }
            if file_type.is_dir() {
                // Path-shaped reference-output trees (`baselines/reference`,
                // `baselines/local`) share `is_detectable_excluded_typescript_path`
                // with the diff loop (#11984 item 2). Name-table dirs already
                // returned above; this catches consecutive-component trees the
                // name table must not list (a bare `baselines` is ordinary
                // source). A declared hand-written descendant keeps the
                // ancestor reachable (#7386).
                if crate::config::is_detectable_excluded_typescript_path(relative)
                    && !crate::config::declared_typescript_handwritten_under(handwritten, relative)
                {
                    skipped_test_places = true;
                    continue;
                }
                let is_changed_ancestor = !ordinary_order_restored && ancestors.contains(relative);
                if is_changed_ancestor || is_changed_parent {
                    preferred.push((is_changed_ancestor, path));
                } else {
                    ordinary.push(path);
                }
            } else if file_type.is_file() && is_candidate_workspace_source(&path) {
                candidates += 1;
                if candidates > max_entries {
                    truncated = true;
                    stop = true;
                    break;
                }
                let relative = relative.to_path_buf();
                if crate::config::path_matches_preview_excluded_patterns(
                    excluded_file_patterns,
                    &relative,
                ) {
                    skipped_test_places = true;
                    continue;
                }
                if !crate::config::is_detectable_excluded_typescript_path(&relative)
                    || crate::config::is_declared_handwritten_typescript_path(
                        handwritten,
                        &relative,
                    )
                {
                    out.push(relative);
                } else {
                    // Beside a declared hand-written file in an excluded folder.
                    skipped_test_places = true;
                }
            } else if file_type.is_file() {
                // A regular file the filters above refused (a `*.generated.*`
                // source, a minified bundle, or a non-source asset): excluded
                // by policy, not a link-hidden entry, so it must not inflate
                // the skipped-link disclosure or the candidate-source cap.
                skipped_test_places |= is_test_file(relative);
            } else if is_special_non_link_file(&file_type) {
                // FIFOs, sockets and devices (Unix) are neither directories,
                // regular files, nor links and cannot carry TypeScript
                // sources. Counting them as skipped links would disclose a
                // symlink/junction limitation a workspace without any link
                // does not have (review #4138): they stay unanalyzed without
                // claiming link-hidden coverage loss.
            } else {
                // Reparse points std does not report as symlinks (notably
                // NTFS junctions on some toolchains) land here: neither dir
                // nor file. They are equally unfollowable — count them in
                // the same disclosure instead of silently dropping the
                // entry (#4104-D).
                skipped_links += 1;
            }
        }
        if stop {
            break;
        }
    }
    #[cfg(test)]
    LAST_WALK_TOTAL_ENTRIES.set(total_entries);
    out.sort();
    if !alias_links.is_empty() {
        skipped_links += aliases_imported_through(root, &out, &alias_links);
    }
    WorkspaceScan {
        files: out,
        truncated,
        skipped_links,
        unlisted_entries,
        skipped_test_places,
    }
}

/// Largest indexed file read when checking for imports through an alias; a
/// bigger file cannot be shown free of one, so it counts as traversing.
const ALIAS_IMPORT_SCAN_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// How many of `aliases` an indexed file may name a path through.
///
/// A parsed file counts when one of its string or template literals is a
/// relative specifier (`./x`, `../x`) that resolves, lexically from the
/// importing file's directory, to the link or a path beneath it. Resolving
/// the specifier decides which directory it names, so no character of the
/// link's or its target's name can be mistaken for a component boundary, and
/// prose, comments and bare specifiers (resolved through disclosed
/// resolution config) do not count. An absolute-looking literal (`/...`)
/// cannot be resolved lexically and counts when it spells `/<name>` as a path
/// component. A file that does not parse cleanly, an unreadable file and an
/// oversized file cannot be ruled out: the first counts on a raw-text
/// `/<name>` match or any character escape, the others always count. Decoded
/// literal values are used, so `'../al\u0069as/lib'` and `'..\u002falias/lib'`
/// match.
///
/// Every indexed file is read once for all the links, on the workers, and one
/// that cannot spell a link's name is ruled out without a parse
/// ([`may_spell_alias`]): the scan used to parse the whole workspace once per
/// link on one thread, half of a warm check on Next.js (#20592).
fn aliases_imported_through(root: &Path, files: &[PathBuf], aliases: &[PathBuf]) -> usize {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Alias {
        name: String,
        needle: String,
        parts: Vec<String>,
        path: PathBuf,
        reached: AtomicBool,
    }
    let (named, unnamed): (Vec<_>, Vec<_>) = aliases
        .iter()
        .partition(|alias| alias.file_name().and_then(|name| name.to_str()).is_some());
    let named: Vec<Alias> = named
        .into_iter()
        .filter_map(|alias| {
            let name = alias.file_name()?.to_str()?;
            Some(Alias {
                name: name.to_string(),
                needle: format!("/{name}"),
                parts: path_parts(alias),
                path: path_parts(alias).iter().collect(),
                reached: AtomicBool::new(false),
            })
        })
        .collect();
    // A link whose name is not UTF-8 cannot be ruled out, so it always counts.
    let unnamed = unnamed.len();
    let overlay = crate::analysis::committed_source::current_overlay();
    let read = |file: &Path| {
        let full = root.join(file);
        let metadata = std::fs::metadata(&full).ok()?;
        if metadata.len() > ALIAS_IMPORT_SCAN_MAX_BYTES {
            return None;
        }
        super::read_source_text(&full).map(super::bounded_read::normalize_crlf)
    };
    files.par_iter().for_each(|file| {
        let open = || {
            named
                .iter()
                .filter(|alias| !alias.reached.load(Ordering::Relaxed))
        };
        if open().next().is_none() {
            return;
        }
        crate::analysis::committed_source::with_overlay(overlay.clone(), || {
            let text = read(file);
            for alias in open() {
                let reaches = text.as_deref().is_none_or(|text| {
                    (file.starts_with(&alias.path) || may_spell_alias(text, &alias.name))
                        && literal_reaches_alias(text, file, &alias.needle, &alias.parts)
                });
                if reaches {
                    alias.reached.store(true, Ordering::Relaxed);
                }
            }
        });
    });
    unnamed
        + named
            .iter()
            .filter(|alias| alias.reached.load(Ordering::Relaxed))
            .count()
}

/// `false` only when no literal of `text`, decoded, can hold `name`.
///
/// A link is reached through a literal that spells the link's name, or by a
/// file already beneath the link. A decoded literal differs from the source
/// text by its escapes: a character escape (`\u0069`) can spell any character,
/// and any other backslash drops out, with the line break after it. `\8` and
/// `\9` leave a tagged template with no decoded value, which counts as
/// reaching the link. A JSX entity (`&#105;`) can spell any character too; the
/// parser leaves it undecoded today, and such a text is parsed regardless. So a
/// text without any of these that does not hold `name` once its backslashes
/// and the breaks after them are gone cannot reach the link, and
/// [`literal_reaches_alias`] would say so.
fn may_spell_alias(text: &str, name: &str) -> bool {
    if text.contains(name)
        || name.contains('\\')
        || has_character_escape(text)
        || text.contains("\\8")
        || text.contains("\\9")
    {
        return true;
    }
    let entity = text.match_indices('&').any(|(start, _)| {
        text[start + 1..]
            .chars()
            .next()
            .is_some_and(|next| next == '#' || next.is_ascii_alphabetic())
    });
    if entity {
        return true;
    }
    let mut pieces = text.split('\\');
    let mut spelled = pieces.next().unwrap_or("").to_string();
    if spelled.len() == text.len() {
        return false;
    }
    for piece in pieces {
        spelled.push_str(
            piece
                .strip_prefix("\r\n")
                .or_else(|| piece.strip_prefix(['\r', '\n', '\u{2028}', '\u{2029}']))
                .unwrap_or(piece),
        );
    }
    spelled.contains(name)
}

/// Normal components of a root-relative path as strings.
fn path_parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

/// Resolve the relative specifier `value` lexically from the directory of the
/// root-relative `file`, returning its root-relative components, or `None`
/// when it is not relative or leaves the root.
fn resolve_relative_specifier(file: &Path, value: &str) -> Option<Vec<String>> {
    if !(value == "." || value == ".." || value.starts_with("./") || value.starts_with("../")) {
        return None;
    }
    let mut parts = path_parts(file.parent().unwrap_or(Path::new("")));
    for part in value.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other.to_string()),
        }
    }
    Some(parts)
}

/// Whether one decoded literal value reaches the alias (see
/// [`aliases_imported_through`]).
fn value_reaches_alias(value: &str, file: &Path, needle: &str, alias_parts: &[String]) -> bool {
    if value.starts_with('/') {
        return names_alias_component(value, needle);
    }
    resolve_relative_specifier(file, value)
        .is_some_and(|resolved| resolved.starts_with(alias_parts))
}

/// `true` when `needle` (`/<name>`) is a path component of `haystack`, not
/// continued by another name character.
fn names_alias_component(haystack: &str, needle: &str) -> bool {
    haystack.match_indices(needle).any(|(start, _)| {
        haystack[start + needle.len()..]
            .chars()
            .next()
            .is_none_or(|next| !(next.is_alphanumeric() || matches!(next, '_' | '-' | '$' | '@')))
    })
}

/// Whether a literal of the parsed file reaches the alias. A file that does
/// not parse cleanly cannot be ruled out: it counts on a raw-text
/// `/<name>` match or any character escape. The parse runs through
/// [`super::parse::parse_on_worker`], so the nesting budget and the
/// large-stack worker apply here as on every other adapter parse; a file the
/// budget refuses, or whose worker fails, is treated like a file that does
/// not parse cleanly (#17468: a deeply nested file reached only through this
/// scan aborted `ripr check` on the walk thread's stack).
fn literal_reaches_alias(text: &str, file: &Path, needle: &str, alias_parts: &[String]) -> bool {
    struct Finder<'n> {
        file: &'n Path,
        needle: &'n str,
        alias_parts: &'n [String],
        found: bool,
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Finder<'_> {
        fn visit_string_literal(&mut self, literal: &oxc_ast::ast::StringLiteral<'a>) {
            self.found |= value_reaches_alias(
                literal.value.as_str(),
                self.file,
                self.needle,
                self.alias_parts,
            );
        }
        fn visit_template_element(&mut self, element: &oxc_ast::ast::TemplateElement<'a>) {
            self.found |= match element.value.cooked.as_deref() {
                Some(cooked) => {
                    value_reaches_alias(cooked, self.file, self.needle, self.alias_parts)
                }
                None => true,
            };
        }
    }
    let owned_needle = needle.to_string();
    let owned_parts = alias_parts.to_vec();
    let parsed = super::parse::parse_on_worker(file, text, move |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut finder = Finder {
            file,
            needle: &owned_needle,
            alias_parts: &owned_parts,
            found: false,
        };
        oxc_ast_visit::Visit::visit_program(&mut finder, &parsed.program);
        Some(finder.found)
    });
    match parsed {
        Ok(Some(found)) => found,
        Ok(None) | Err(_) => names_alias_component(text, needle) || has_character_escape(text),
    }
}

/// `true` when `text` has a backslash followed by `u`, `x` or an octal digit.
fn has_character_escape(text: &str) -> bool {
    text.match_indices('\\').any(|(start, _)| {
        text[start + 1..]
            .chars()
            .next()
            .is_some_and(|next| matches!(next, 'u' | 'x' | '0'..='7'))
    })
}

/// `true` when the symlink at `path` hides nothing the walk would index.
///
/// A file link whose own name the TypeScript adapter does not index (not a
/// source extension, or a generated or minified name the walk refuses) has
/// nothing indexable behind it (h3's `docs/5.migration/0.index.md` link made
/// every h3 analysis partial). Only the target's file-ness is read, never its
/// content.
///
/// A directory link is an alias when its canonical target is a directory
/// inside the canonical root with no excluded component: the walk visits
/// the target under its real path, so the link adds no file (zod's
/// `.tools/skills -> ../.agent/skills`). A target outside the root, in an
/// excluded directory, a dangling link or a failed stat is "could hide
/// sources" and stays disclosed.
fn classify_symlink(path: &Path, root: &Path) -> LinkKind {
    let Ok(metadata) = std::fs::metadata(path) else {
        return LinkKind::MayHideSources;
    };
    if metadata.is_file() {
        return if !TypeScriptAdapter.accepts_path(path)
            || is_detectable_generated_typescript_path(path)
        {
            LinkKind::Harmless
        } else {
            LinkKind::MayHideSources
        };
    }
    if metadata.is_dir() && directory_link_aliases_walked_directory(path, root) {
        LinkKind::DirectoryAlias
    } else {
        LinkKind::MayHideSources
    }
}

enum LinkKind {
    Harmless,
    /// Aliases a directory the walk indexes under its real path; hides
    /// nothing unless an indexed file imports through the link.
    DirectoryAlias,
    MayHideSources,
}

fn directory_link_aliases_walked_directory(path: &Path, root: &Path) -> bool {
    let (Ok(target), Ok(root)) = (std::fs::canonicalize(path), std::fs::canonicalize(root)) else {
        return false;
    };
    // The walk silently skips a directory it cannot list, so an alias of one
    // would hide sources the walk never saw.
    std::fs::read_dir(&target).is_ok()
        && target
            .strip_prefix(&root)
            .is_ok_and(|relative| !crate::config::is_detectable_excluded_typescript_path(relative))
}

/// `true` for directory entry types that are neither directories, regular
/// files, nor links (FIFOs, sockets, character/block devices on Unix). Such
/// entries cannot contain or stand in for TypeScript sources, so discovery
/// skips them without counting them toward the `skipped_links` disclosure.
#[cfg(unix)]
fn is_special_non_link_file(file_type: &std::fs::FileType) -> bool {
    use std::os::unix::fs::FileTypeExt;
    file_type.is_fifo()
        || file_type.is_socket()
        || file_type.is_char_device()
        || file_type.is_block_device()
}

/// Non-Unix platforms expose no FIFO/socket/device entry types through
/// `std::fs::read_dir`; every non-dir/non-file entry is a reparse point and
/// stays in the `skipped_links` disclosure.
#[cfg(not(unix))]
fn is_special_non_link_file(_file_type: &std::fs::FileType) -> bool {
    false
}

#[cfg(test)]
mod tests;
