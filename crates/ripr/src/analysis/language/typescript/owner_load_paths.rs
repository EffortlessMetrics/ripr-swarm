//! Every way a test can load an owner's module (#21823).
//!
//! A rule that withdraws credit because "no assertion here can see the
//! change" is wrong as soon as another test reaches the owner by a path the
//! rule never read: a wrapper two modules away, a renamed re-export, a path
//! alias, a script started as a child process. Following imports forward from
//! the tests misses each specifier the resolver cannot place.
//!
//! This reader goes the other way. Starting at the owner's module it marks
//! every source file that names a marked file, by a resolved specifier or by
//! the last segment of any path it spells, and every file that loads modules
//! in a way it cannot read. A file that only re-exports passes on the names it
//! re-exports. A marked test, configuration or setup file, other than a test
//! file whose own calls the caller has read, refuses.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Marks beyond this many files refuse: the owner is too widely used to show
/// that no test reaches it unseen.
const MARK_LIMIT: usize = 400;

/// Text that loads modules, or starts a process, from a computed name.
const COMPUTED_LOADS: [&str; 9] = [
    ".glob(",
    "readdir",
    "child_process",
    "worker_threads",
    "execa",
    "createRequire",
    "eval(",
    "new Function",
    "importModule(",
];

/// Packages a manifest may leave unlisted: Node's own modules and test tools.
const KNOWN_PACKAGES: [&str; 25] = [
    "assert",
    "buffer",
    "crypto",
    "events",
    "fs",
    "http",
    "https",
    "os",
    "path",
    "perf_hooks",
    "process",
    "querystring",
    "readline",
    "stream",
    "timers",
    "url",
    "util",
    "zlib",
    "vitest",
    "jest",
    "@jest/globals",
    "mocha",
    "chai",
    "sinon",
    "bun:test",
];

/// Script-side extensions a specifier may spell.
const SCRIPT_EXTENSIONS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// How a statement binds what it loads.
#[derive(Clone, Debug, PartialEq)]
enum Clause {
    /// `import type`, erased at run time.
    TypeOnly,
    /// `import './x'`, which runs the module and binds nothing.
    SideEffect,
    /// `(imported, local)` pairs; a default import reads `default`.
    Named(Vec<(String, String)>),
    /// `export { a as b } from`: `(imported, exported)` pairs.
    PassNamed(Vec<(String, String)>),
    /// `export * from`.
    PassAll,
    /// A namespace, an expression or anything else.
    Whole,
}

/// The file a load names.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    File(usize),
    /// A listed package, a Node module or an existing data file.
    Outside,
    /// Nothing this reader can place.
    Unknown,
}

struct Load {
    clause: Clause,
    target: Target,
}

struct SourceFile {
    path: PathBuf,
    text: String,
    loads: Vec<Load>,
    /// Loads or starts something this reader cannot place.
    opaque: bool,
    /// A test, configuration or setup file: it runs without being imported.
    root: bool,
}

/// What a marked file gives a file that loads it.
#[derive(Clone, Debug, PartialEq)]
enum Mark {
    /// Only these exports lead to the owner.
    Names(BTreeSet<String>),
    /// Any use of the file may run the owner.
    Any,
}

/// Whether tests can reach `owner` only through the calls already read.
/// `read` maps each such test file to the local names those calls used.
pub(crate) fn owner_is_loaded_only_by(
    owner: &TypeScriptOwner,
    read: &BTreeMap<PathBuf, BTreeSet<String>>,
    root: &Path,
) -> bool {
    let Some(files) = source_files(root) else {
        return false;
    };
    let Some(owner_at) = files.iter().position(|file| file.path == owner.file) else {
        return false;
    };
    let mut marks: BTreeMap<usize, Mark> = files
        .iter()
        .enumerate()
        .filter(|(_, file)| file.opaque)
        .map(|(at, _)| (at, Mark::Any))
        .collect();
    if marks.contains_key(&owner_at) {
        return false;
    }
    marks.insert(
        owner_at,
        Mark::Names(exported_names(owner, &files[owner_at].text)),
    );
    let mut waiting: Vec<usize> = marks.keys().copied().collect();
    while let Some(target) = waiting.pop() {
        if marks.len() > MARK_LIMIT {
            return false;
        }
        let Some(mark) = marks.get(&target).cloned() else {
            continue;
        };
        for (at, file) in files.iter().enumerate() {
            let read_here = read.get(&file.path);
            let Some(found) = use_of(file, target, &files[target].path, &mark, read_here) else {
                continue;
            };
            // The owner's module, a test, a configuration or a setup file
            // that leads back to the owner is another way in.
            if at == owner_at || file.root || read_here.is_some() {
                return false;
            }
            let merged = match (marks.get(&at), found) {
                (Some(Mark::Any), _) | (_, Mark::Any) => Mark::Any,
                (Some(Mark::Names(old)), Mark::Names(new)) => {
                    Mark::Names(old.union(&new).cloned().collect())
                }
                (None, names) => names,
            };
            if marks.get(&at) != Some(&merged) {
                marks.insert(at, merged);
                waiting.push(at);
            }
        }
    }
    // An opaque test file is marked from the start and never "found" above.
    !files
        .iter()
        .enumerate()
        .any(|(at, file)| marks.contains_key(&at) && (file.root || read.contains_key(&file.path)))
}

/// How `file` uses `target`, or `None` when it cannot run the owner through
/// it. `read` holds the local names whose calls the caller already read.
fn use_of(
    file: &SourceFile,
    target: usize,
    target_path: &Path,
    mark: &Mark,
    read: Option<&BTreeSet<String>>,
) -> Option<Mark> {
    if spells_path(file, target_path) {
        return Some(Mark::Any);
    }
    let mut passed: BTreeSet<String> = BTreeSet::new();
    for load in file
        .loads
        .iter()
        .filter(|load| load.target == Target::File(target))
    {
        match (&load.clause, mark) {
            (Clause::TypeOnly, _) | (Clause::SideEffect, Mark::Names(_)) => {}
            (Clause::Named(pairs), Mark::Names(names)) => {
                let read_all = pairs
                    .iter()
                    .filter(|(imported, _)| names.contains(imported))
                    .all(|(_, local)| read.is_some_and(|read| read.contains(local)));
                if !read_all {
                    return Some(Mark::Any);
                }
            }
            (Clause::PassNamed(pairs), Mark::Names(names)) => passed.extend(
                pairs
                    .iter()
                    .filter(|(imported, _)| names.contains(imported))
                    .map(|(_, exported)| exported.clone()),
            ),
            (Clause::PassNamed(pairs), Mark::Any) => {
                passed.extend(pairs.iter().map(|(_, exported)| exported.clone()));
            }
            (Clause::PassAll, Mark::Names(names)) => {
                passed.extend(names.iter().filter(|name| *name != "default").cloned());
            }
            _ => return Some(Mark::Any),
        }
    }
    (!passed.is_empty()).then_some(Mark::Names(passed))
}

/// The names other modules may load the owner by: its own, `default`, and
/// every word on a line of its module that exports something.
fn exported_names(owner: &TypeScriptOwner, module: &str) -> BTreeSet<String> {
    let masked = ts_mask_literals_and_comments(module);
    let mut names = BTreeSet::from([owner.name.clone(), "default".to_string()]);
    let mut in_list = false;
    for line in masked.lines() {
        let opens = line.trim_start().starts_with("export {") || line.contains("exports");
        if (opens || in_list) && super::classifier::word_occurrences(line, &owner.name) > 0 {
            names.extend(words(line).map(str::to_string));
        }
        in_list = (opens || in_list) && !line.contains('}');
    }
    names
}

/// Whether text outside a load statement spells a path whose last segment is
/// `target`'s file name: `new URL('../src/b.ts', ..)`, `'node src/cli.mjs'`,
/// `vi.importActual('../src/b')`. A title such as `describe('b', ..)` has
/// neither a directory nor an extension and does not count.
fn spells_path(file: &SourceFile, target: &Path) -> bool {
    let (Some(stem), text) = (
        target.file_stem().and_then(|stem| stem.to_str()),
        file.text.as_str(),
    ) else {
        return true;
    };
    let directory = target
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        .filter(|_| stem == "index");
    [Some(stem), directory]
        .into_iter()
        .flatten()
        .any(|segment| {
            text.match_indices(segment).any(|(at, _)| {
                let before = text[..at].chars().next_back();
                let after = &text[at + segment.len()..];
                let extension = SCRIPT_EXTENSIONS.iter().find_map(|extension| {
                    after
                        .strip_prefix('.')?
                        .strip_prefix(extension)
                        .filter(|rest| ends_path(rest))
                });
                let in_directory = before == Some('/');
                let starts_text = before.is_some_and(|c| matches!(c, '\'' | '"' | '`' | ' '));
                ((in_directory && (extension.is_some() || ends_path(after)))
                    || (starts_text && extension.is_some()))
                    && !in_static_load(text, at)
            })
        })
}

/// Whether the text after a path segment ends the path.
fn ends_path(rest: &str) -> bool {
    rest.chars()
        .next()
        .is_none_or(|c| c.is_whitespace() || matches!(c, '\'' | '"' | '`' | ',' | ']'))
}

/// Whether the quoted text holding `at` is the specifier of a load statement,
/// which [`loads_in`] already placed.
fn in_static_load(text: &str, at: usize) -> bool {
    let Some(open) = text[..at].rfind(['\'', '"', '`']) else {
        return false;
    };
    let before = text[..open].trim_end();
    ["from", "import", "require("]
        .iter()
        .any(|keyword| before.ends_with(keyword))
        || before.ends_with("import(")
}

/// The scanned source files with their loads, or `None` when the scan cannot
/// show all of them.
fn source_files(root: &Path) -> Option<Vec<SourceFile>> {
    let scan = super::collect_workspace_typescript_files_with_handwritten(root, &[], &[]);
    if scan.truncated || scan.skipped_links > 0 || scan.unlisted_entries > 0 {
        return None;
    }
    let paths: Vec<PathBuf> = scan
        .files
        .iter()
        .map(|path| path.strip_prefix(root).unwrap_or(path).to_path_buf())
        .collect();
    let at: BTreeMap<String, usize> = paths
        .iter()
        .enumerate()
        .map(|(at, path)| (super::paths::normalized_path(path), at))
        .collect();
    let manifests = Manifests::read(root, &paths);
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let text = source_text(&path, root)?;
        let loads: Vec<Load> = loads_in(&text)
            .into_iter()
            .map(|(clause, specifier)| Load {
                target: if clause == Clause::TypeOnly {
                    Target::Outside
                } else {
                    target_of(&path, specifier, &at, &manifests, root)
                },
                clause,
            })
            .collect();
        let opaque =
            loads.iter().any(|load| load.target == Target::Unknown) || has_computed_load(&text);
        files.push(SourceFile {
            root: runs_unimported(&path, &text),
            loads,
            opaque,
            path,
            text,
        });
    }
    files.extend(
        manifests
            .scripts
            .into_iter()
            .map(|(path, text)| SourceFile {
                path,
                text,
                loads: Vec::new(),
                opaque: false,
                root: true,
            }),
    );
    Some(files)
}

fn source_text(file: &Path, root: &Path) -> Option<String> {
    let bytes = crate::analysis::committed_source::read_source_bytes(root, file).ok()??;
    super::decode_source_bytes(bytes).map(super::bounded_read::normalize_crlf)
}

/// Whether a runner, a tool or a person starts `path` without another source
/// file importing it. A configuration file counts when it may name a setup
/// file; one that only lists build entries does not.
fn runs_unimported(path: &Path, text: &str) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    super::is_test_file(path)
        || super::is_name_only_test_file(path)
        || ["setup", "test", "spec"]
            .iter()
            .any(|word| name.contains(word))
        || (name.contains("config") && ["setup", "Setup"].iter().any(|word| text.contains(word)))
        || path.parent().is_some_and(|parent| {
            parent.components().any(|part| {
                let part = part.as_os_str().to_string_lossy().to_ascii_lowercase();
                ["test", "spec", "e2e"]
                    .iter()
                    .any(|word| part.contains(word))
            })
        })
}

/// What the package manifests say about names and about running tests.
struct Manifests {
    /// Names of the workspace's own packages.
    own: BTreeSet<String>,
    listed: BTreeSet<String>,
    /// Test configuration and scripts, as files that spell paths.
    scripts: Vec<(PathBuf, String)>,
}

impl Manifests {
    fn read(root: &Path, files: &[PathBuf]) -> Self {
        let directories: BTreeSet<&Path> = files
            .iter()
            .flat_map(|file| file.ancestors().skip(1))
            .collect();
        let mut read = Self {
            own: BTreeSet::new(),
            listed: BTreeSet::new(),
            scripts: Vec::new(),
        };
        for directory in directories {
            for runner in [
                ".mocharc.json",
                ".mocharc.yml",
                ".mocharc.yaml",
                ".mocharc.jsonc",
            ] {
                let path = directory.join(runner);
                if let Some(text) = source_text(&path, root) {
                    read.scripts.push((path, text));
                }
            }
            let path = directory.join("package.json");
            let Some(manifest) = source_text(&path, root)
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            else {
                continue;
            };
            if let Some(name) = manifest.get("name").and_then(serde_json::Value::as_str) {
                read.own.insert(name.to_string());
            }
            for (key, value) in manifest.as_object().into_iter().flatten() {
                if key.to_ascii_lowercase().ends_with("dependencies") {
                    read.listed.extend(
                        value
                            .as_object()
                            .into_iter()
                            .flatten()
                            .map(|(name, _)| name.clone()),
                    );
                }
            }
            let test_scripts = manifest
                .get("scripts")
                .and_then(serde_json::Value::as_object)
                .into_iter()
                .flatten()
                .filter(|(name, _)| name.contains("test"))
                .map(|(_, script)| script.to_string());
            let runs: Vec<String> = ["jest", "mocha", "vitest", "ava", "tap"]
                .iter()
                .filter_map(|key| manifest.get(key))
                .map(serde_json::Value::to_string)
                .chain(test_scripts)
                .collect();
            read.scripts.push((path, runs.join("\n")));
        }
        read
    }
}

/// The file `specifier` names in `from`.
fn target_of(
    from: &Path,
    specifier: &str,
    files: &BTreeMap<String, usize>,
    manifests: &Manifests,
    root: &Path,
) -> Target {
    if !specifier.starts_with('.') {
        let mut segments = specifier.split('/');
        let first = segments.next().unwrap_or_default();
        let package = match segments.next() {
            Some(second) if first.starts_with('@') => format!("{first}/{second}"),
            _ => first.to_string(),
        };
        let known = specifier.starts_with("node:")
            || KNOWN_PACKAGES.contains(&package.as_str())
            || manifests.listed.contains(&package);
        return if known && !manifests.own.contains(&package) {
            Target::Outside
        } else {
            Target::Unknown
        };
    }
    let Some(base) = super::paths::relative_import_base(from, specifier) else {
        return Target::Unknown;
    };
    let base_text = super::paths::normalized_path(&base);
    let candidates = if base_text.is_empty() {
        SCRIPT_EXTENSIONS
            .iter()
            .map(|extension| format!("index.{extension}"))
            .collect()
    } else {
        super::setup_file_mocks::module_file_candidates(&base_text)
    };
    // A directory's manifest may name any entry file.
    if root.join(&base).join("package.json").is_file() {
        return Target::Unknown;
    }
    if let Some(at) = candidates.iter().find_map(|path| files.get(path)) {
        return Target::File(*at);
    }
    let data = base
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension,
                "json"
                    | "css"
                    | "scss"
                    | "less"
                    | "svg"
                    | "png"
                    | "txt"
                    | "md"
                    | "html"
                    | "graphql"
            )
        });
    if data && root.join(&base).is_file() {
        Target::Outside
    } else {
        Target::Unknown
    }
}

/// Whether `text` loads a module, or starts a program, from a name that is
/// not one plain quoted specifier.
fn has_computed_load(text: &str) -> bool {
    COMPUTED_LOADS.iter().any(|load| text.contains(load))
        || ["require", "import"].iter().any(|keyword| {
            text.match_indices(keyword).any(|(at, _)| {
                starts_word(&text[..at])
                    && text[at + keyword.len()..]
                        .trim_start()
                        .strip_prefix('(')
                        .is_some_and(|rest| plain_specifier(rest, true).is_none())
            })
        })
}

/// Whether a keyword after `before` stands alone: not the end of a longer
/// name nor a member (`x.require`), though a spread (`...require(..)`) is.
fn starts_word(before: &str) -> bool {
    before.ends_with("...")
        || !before
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))
}

/// The quoted specifier `rest` opens with. With `call`, only a `)` or a `,`
/// may follow it.
fn plain_specifier(rest: &str, call: bool) -> Option<&str> {
    let rest = rest.trim_start();
    let quote = rest
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let (specifier, after) = rest[1..].split_once(quote)?;
    let plain = !specifier.is_empty()
        && !specifier.contains([' ', '\n', '\\'])
        && !specifier.contains("${");
    (plain && (!call || after.trim_start().starts_with([')', ',']))).then_some(specifier)
}

/// Every load a source spells with one quoted specifier. A load in a comment
/// or a string only adds one.
fn loads_in(text: &str) -> Vec<(Clause, &str)> {
    let mut found = Vec::new();
    for keyword in ["from", "import", "require"] {
        for (at, _) in text.match_indices(keyword) {
            let before = &text[..at];
            if !starts_word(before) {
                continue;
            }
            let rest = text[at + keyword.len()..].trim_start();
            if let Some(call) = rest.strip_prefix('(').filter(|_| keyword != "from") {
                if let Some(specifier) = plain_specifier(call, true) {
                    let clause = if keyword == "require" {
                        required_clause(before, call)
                    } else {
                        Clause::Whole
                    };
                    found.push((clause, specifier));
                }
            } else if keyword != "require"
                && let Some(specifier) = plain_specifier(rest, false)
            {
                let clause = if keyword == "from" {
                    static_clause(before)
                } else {
                    Clause::SideEffect
                };
                found.push((clause, specifier));
            }
        }
    }
    found
}

/// The binding of the statement `before` leaves open at its `from`.
fn static_clause(before: &str) -> Clause {
    let opened = |word: &str| {
        before
            .match_indices(word)
            .filter(|(at, _)| {
                before[..*at].trim_end_matches([' ', '\t']).is_empty()
                    || before[..*at]
                        .trim_end_matches([' ', '\t'])
                        .ends_with(['\n', ';', '/'])
            })
            .map(|(at, _)| at)
            .last()
    };
    let Some(start) = opened("import").max(opened("export")) else {
        return Clause::Whole;
    };
    let statement = &before[start..];
    if statement.contains(['(', ';', '=', '\'', '"', '`']) || statement.contains("//") {
        return Clause::Whole;
    }
    let (passes, body) = match statement.strip_prefix("export") {
        Some(body) => (true, body.trim()),
        None => (false, statement.trim_start_matches("import").trim()),
    };
    if body
        .strip_prefix("type ")
        .is_some_and(|rest| !rest.trim().is_empty())
    {
        return Clause::TypeOnly;
    }
    let (whole, list) = match body.split_once('{') {
        Some((whole, list)) => match list.trim_end().strip_suffix('}') {
            Some(list) => (whole.trim().trim_end_matches(',').trim(), list),
            None => return Clause::Whole,
        },
        None => (body, ""),
    };
    let mut pairs = named_pairs(list, " as ");
    if passes {
        return match whole {
            "" => Clause::PassNamed(pairs),
            "*" => Clause::PassAll,
            _ => Clause::Whole,
        };
    }
    if whole.contains(['*', ',']) {
        return Clause::Whole;
    }
    if !whole.is_empty() {
        pairs.push(("default".to_string(), whole.to_string()));
    }
    Clause::Named(pairs)
}

/// The binding of `const x = require('y')` and `const { a, b: c } =
/// require('y')`. A plain name holds the whole module, which is the owner when
/// the module exports only it; its local reads as `default`.
fn required_clause(before: &str, call: &str) -> Clause {
    let line = before.rsplit(['\n', ';']).next().unwrap_or_default().trim();
    let ends = call
        .split_once(')')
        .is_some_and(|(_, after)| after.is_empty() || after.starts_with([';', '\n']));
    let bound = ["const ", "let ", "var "]
        .iter()
        .find_map(|keyword| line.strip_prefix(keyword))
        .and_then(|rest| rest.trim().strip_suffix('='))
        .map(str::trim);
    match bound.filter(|_| ends) {
        Some(name) if words(name).eq([name]) => {
            Clause::Named(vec![("default".to_string(), name.to_string())])
        }
        Some(list) => list
            .strip_prefix('{')
            .and_then(|list| list.strip_suffix('}'))
            .filter(|list| !list.contains(['{', '=', '.']))
            .map_or(Clause::Whole, |list| Clause::Named(named_pairs(list, ":"))),
        None => Clause::Whole,
    }
}

/// `a, b as c` as `(imported, local)` pairs; `type` items are erased.
fn named_pairs(list: &str, rename: &str) -> Vec<(String, String)> {
    list.split(',')
        .map(|item| item.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|item| !item.is_empty() && !item.starts_with("type "))
        .map(|item| match item.split_once(rename) {
            Some((from, to)) => (from.trim().to_string(), to.trim().to_string()),
            None => (item.clone(), item),
        })
        .collect()
}

/// The words of source text, in order.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
        .filter(|word| !word.is_empty())
}
