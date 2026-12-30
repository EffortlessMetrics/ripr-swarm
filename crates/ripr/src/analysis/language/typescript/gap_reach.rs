//! Diff scoping for the `typescript_test_extraction_partial` disclosure (#10436).
//!
//! The test index is workspace-wide, so one registration the extractor drops
//! (a loop over non-literal data, a wrapper-passed `it`) anywhere in a large
//! repository made every analysis of it partial, however unrelated the diff.
//! A gap only matters when a test in that file could be related to code the
//! diff changed. This answers that question conservatively: the gap file
//! matters unless its whole local import closure is resolved and provably
//! never reaches a changed file or names a changed owner.
//!
//! Every uncertain step answers "may reach": an import that does not resolve to
//! a workspace file, a non-literal `import()` / `require()`, a bare specifier
//! the alias map or a workspace package could resolve, a bundler alias, or a
//! closure past the file budget. A wrong "cannot reach" would hide a real
//! partial result; a wrong "may reach" only keeps today's disclosure.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::TsAliasMap;
use super::paths::normalized_path;
use super::tsconfig::TsAliasUnresolveCause;

/// Files followed from one gap file before giving up and keeping the gap.
const CLOSURE_FILE_BUDGET: usize = 400;

const SOURCE_EXTENSIONS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// Specifier extensions that are assets, not code with imports of their own.
const ASSET_EXTENSIONS: [&str; 9] = [
    "json", "css", "scss", "less", "svg", "png", "txt", "md", "wasm",
];

/// Calls whose first literal argument is a module specifier. The opening
/// parenthesis may follow whitespace or comments (`require ('x')`).
const SPECIFIER_CALLS: [&str; 6] = [
    "require",
    "import",
    "mock",
    "doMock",
    "importActual",
    "requireActual",
];

/// Constructs that load modules by a pattern or a computed name.
const OPAQUE_LOADERS: [&str; 5] = [
    "import.meta.glob",
    "require.context",
    "createRequire",
    "module.require",
    "import.meta.resolve",
];

pub(super) struct GapReach<'a> {
    /// Workspace sources keyed by normalized path.
    sources: &'a HashMap<String, &'a String>,
    changed: HashSet<String>,
    needles: Vec<String>,
    alias_map: Option<&'a TsAliasMap>,
    package_names: Vec<String>,
    /// The root `package.json` `exports` map, for the package's own name.
    package_exports: Option<serde_json::Value>,
    /// Scoping is off: a bundler alias or a cross-language consumer exists.
    disabled: bool,
    /// Directories whose own tsconfig remaps resolution for files beneath them.
    remapped_dirs: Vec<String>,
}

impl<'a> GapReach<'a> {
    pub(super) fn new(
        sources: &'a HashMap<String, &'a String>,
        changed_paths: &[String],
        owner_names: impl IntoIterator<Item = String>,
        alias_map: Option<&'a TsAliasMap>,
        root: &Path,
        cross_language_consumer: bool,
    ) -> Self {
        let package_json =
            super::bounded_read::read_config_capped(root, &root.join("package.json")).ok();
        let package_names = package_json
            .as_deref()
            .map(package_json_name)
            .into_iter()
            .flatten()
            .collect();
        let package_exports = package_json
            .as_deref()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .and_then(|manifest| manifest.get("exports").cloned());
        // A bundler, transpiler or test-runner alias is invisible to tsconfig.
        // Any config mentioning one makes every bare specifier suspect, so keep
        // the workspace-wide disclosure.
        let hiding = resolution_config_hides_imports(root, alias_map);
        let mut needles: Vec<String> = owner_names
            .into_iter()
            .filter(|name| !name.is_empty())
            .collect();
        needles.sort();
        needles.dedup();
        Self {
            sources,
            changed: changed_paths.iter().cloned().collect(),
            needles,
            alias_map,
            package_names,
            package_exports,
            disabled: hiding.everywhere || cross_language_consumer,
            remapped_dirs: hiding.dirs,
        }
    }

    /// Whether a test in `gap_file` could be related to the changed code.
    pub(super) fn may_reach(&self, gap_file: &Path) -> bool {
        if self.disabled {
            return true;
        }
        let start = normalized_path(gap_file);
        let mut seen: HashSet<String> = HashSet::new();
        let mut queue = vec![start];
        while let Some(path) = queue.pop() {
            if !seen.insert(path.clone()) {
                continue;
            }
            if seen.len() > CLOSURE_FILE_BUDGET
                || self.changed.contains(&path)
                || self.is_under_remapped_dir(&path)
            {
                return true;
            }
            let Some(source) = self.sources.get(&path) else {
                return true;
            };
            if self
                .needles
                .iter()
                .any(|needle| source.contains(needle.as_str()))
            {
                return true;
            }
            let Some(specifiers) = module_specifiers(source) else {
                return true;
            };
            for specifier in specifiers {
                match self.follow(&path, &specifier) {
                    Follow::External => {}
                    Follow::Files(files) => queue.extend(files),
                    Follow::MayReach => return true,
                }
            }
        }
        false
    }

    fn is_under_remapped_dir(&self, path: &str) -> bool {
        self.remapped_dirs.iter().any(|dir| {
            path.strip_prefix(dir.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    fn follow(&self, from: &str, specifier: &str) -> Follow {
        if specifier.starts_with('.') {
            return self.follow_relative(from, specifier);
        }
        if specifier.starts_with("node:") {
            return Follow::External;
        }
        // Path-like or conventional alias prefixes a bundler could map.
        if specifier.starts_with(['/', '~', '#', '$']) || specifier.starts_with("@/") {
            return Follow::MayReach;
        }
        if let Some(name) = self
            .package_names
            .iter()
            .find(|name| specifier == name.as_str() || specifier.starts_with(&format!("{name}/")))
        {
            return self.follow_self_import(name, specifier);
        }
        if let Some(map) = self.alias_map {
            let unresolved_by_design = matches!(
                map.unresolve_cause_for(specifier),
                TsAliasUnresolveCause::PatternUnmatched | TsAliasUnresolveCause::NoPatterns
            );
            if map.resolve(specifier).is_some()
                || map.workspace_package_dir_for(specifier).is_some()
                || !unresolved_by_design
            {
                return Follow::MayReach;
            }
        }
        Follow::External
    }

    /// A package importing its own name resolves through `exports`. The
    /// adapter's resolver is authoritative where it resolves (including a
    /// build-output export mirrored to `src/`); otherwise only targets that
    /// are workspace sources are followed, and an unscanned build output
    /// relates nothing. A missing or pattern entry keeps the gap.
    fn follow_self_import(&self, name: &str, specifier: &str) -> Follow {
        // The adapter's own resolver maps a build-output export back to its
        // `src/` counterpart; follow exactly the file it relates tests to.
        if let Some(map) = self.alias_map {
            if let Some(resolved) = map.resolve(specifier) {
                let resolved = normalized_path(&resolved);
                return if self.sources.contains_key(&resolved) {
                    Follow::Files(vec![resolved])
                } else {
                    Follow::MayReach
                };
            }
            if map.workspace_package_dir_for(specifier).is_some() {
                return Follow::MayReach;
            }
            // A `paths` key claims the specifier but names no single file
            // (a tie, or projects that disagree). The compiler still takes
            // the alias, not the manifest export, so the target is unknown.
            if map.has_tsconfig() && map.paths_key_matches(specifier) {
                return Follow::MayReach;
            }
        }
        let Some(exports) = &self.package_exports else {
            return Follow::MayReach;
        };
        let subpath = match specifier.strip_prefix(name) {
            Some("") => ".".to_string(),
            Some(rest) => format!(".{rest}"),
            None => return Follow::MayReach,
        };
        let entry = match exports {
            serde_json::Value::Object(map) if map.keys().any(|key| key.starts_with('.')) => {
                match map.get(&subpath) {
                    Some(entry) => entry,
                    None => return Follow::MayReach,
                }
            }
            other if subpath == "." => other,
            _ => return Follow::MayReach,
        };
        let mut targets = Vec::new();
        let mut pending = vec![entry];
        while let Some(value) = pending.pop() {
            match value {
                serde_json::Value::String(target) => targets.push(target.as_str()),
                serde_json::Value::Object(map) => pending.extend(map.values()),
                serde_json::Value::Array(items) => pending.extend(items),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for target in targets {
            let Some(relative) = target.strip_prefix("./") else {
                return Follow::MayReach;
            };
            if relative.contains('*') {
                return Follow::MayReach;
            }
            if self.sources.contains_key(relative) {
                found.push(relative.to_string());
            }
        }
        if found.is_empty() {
            Follow::External
        } else {
            Follow::Files(found)
        }
    }

    fn follow_relative(&self, from: &str, specifier: &str) -> Follow {
        let extension = Path::new(specifier)
            .extension()
            .and_then(|extension| extension.to_str());
        if extension.is_some_and(|extension| ASSET_EXTENSIONS.contains(&extension)) {
            return Follow::External;
        }
        let dir = from.rsplit_once('/').map_or("", |(dir, _)| dir);
        let Some(joined) = join_normalized(dir, specifier) else {
            return Follow::MayReach;
        };
        let mut candidates = vec![joined.clone()];
        // ESM TypeScript spells the emitted extension: `./x.js` is `./x.ts`.
        let stem = ["js", "mjs", "cjs", "jsx"]
            .iter()
            .find_map(|ext| joined.strip_suffix(&format!(".{ext}")));
        let bases = std::iter::once(joined.as_str()).chain(stem);
        for base in bases {
            for ext in SOURCE_EXTENSIONS {
                candidates.push(format!("{base}.{ext}"));
                candidates.push(format!("{base}/index.{ext}"));
            }
        }
        let found: Vec<String> = candidates
            .into_iter()
            .filter(|candidate| self.sources.contains_key(candidate))
            .collect();
        if found.is_empty() {
            Follow::MayReach
        } else {
            Follow::Files(found)
        }
    }
}

enum Follow {
    External,
    Files(Vec<String>),
    MayReach,
}

/// Where a resolution-hiding config applies.
#[derive(Default)]
struct ConfigHiding {
    /// Resolution is remapped somewhere the scan cannot localize.
    everywhere: bool,
    /// A nested package tsconfig that extends, references or sets `paths`
    /// remaps only files beneath its own directory (relative, `/`-separated).
    dirs: Vec<String>,
    /// A runner config names a custom resolver, which can load any module for
    /// any specifier.
    resolver: bool,
}

impl ConfigHiding {
    fn everywhere() -> Self {
        Self {
            everywhere: true,
            dirs: Vec::new(),
            resolver: false,
        }
    }
}

/// Whether some config in the workspace can load a different module for an
/// import written in `file` (relative to `root`). An affirmative claim about
/// what a test receives through an import must not survive this (#11034).
pub(super) fn import_may_be_remapped(
    root: &Path,
    alias_map: Option<&TsAliasMap>,
    file: &Path,
) -> bool {
    let hiding = resolution_config_hides_imports(root, alias_map);
    let file = file.to_string_lossy().replace('\\', "/");
    hiding.everywhere
        || hiding.dirs.iter().any(|dir| {
            file.strip_prefix(dir.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        })
}

/// A positive module-identity proof cannot rely on a spelling when a runner
/// or package config can redirect that spelling.
pub(super) fn has_hidden_resolution(root: &Path, alias_map: Option<&TsAliasMap>) -> bool {
    let hiding = resolution_config_hides_imports(root, alias_map);
    hiding.everywhere || !hiding.dirs.is_empty()
}

/// [`has_hidden_resolution`], or a custom resolver in a runner config.
pub(super) fn runner_may_remap(root: &Path, alias_map: Option<&TsAliasMap>) -> bool {
    let hiding = resolution_config_hides_imports(root, alias_map);
    hiding.everywhere || hiding.resolver || !hiding.dirs.is_empty()
}

/// Config that lets a bare or relative specifier resolve somewhere the import
/// scan cannot see. Checked over every `tsconfig*` / `jsconfig*` / `package.json`
/// within a few levels of the root, since a package-level config is not loaded
/// by the alias map.
fn resolution_config_hides_imports(root: &Path, alias_map: Option<&TsAliasMap>) -> ConfigHiding {
    const ALWAYS: [&str; 8] = [
        "rootDirs",
        "moduleNameMapper",
        "moduleDirectories",
        "modulePaths",
        "plugin-alias",
        "module-resolver",
        "_moduleAliases",
        "tsconfig-paths",
    ];
    let mut pending = vec![(root.to_path_buf(), 0usize)];
    let mut visited = 0usize;
    let mut hiding = ConfigHiding::default();
    while let Some((dir, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let skipped = name.starts_with('.')
                    || matches!(name.as_str(), "node_modules" | "target" | "dist" | "build");
                if !skipped && depth < 4 {
                    pending.push((path, depth + 1));
                }
                continue;
            }
            let is_ts_config = (name.starts_with("tsconfig") || name.starts_with("jsconfig"))
                && name.ends_with(".json");
            if !is_ts_config && name != "package.json" && !is_tool_config(&name) {
                continue;
            }
            visited += 1;
            if visited > 200 {
                return ConfigHiding::everywhere();
            }
            let Ok(text) = super::bounded_read::read_config_capped(root, &path) else {
                return ConfigHiding::everywhere();
            };
            if ALWAYS.iter().any(|marker| text.contains(marker)) || mentions_alias_key(&text) {
                return ConfigHiding::everywhere();
            }
            hiding.resolver |= !is_ts_config && names_custom_resolver(&text);
            if is_ts_config {
                // TypeScript decodes JSONC keys, including `\u` escapes. The
                // alias loader does too, so a raw spelling check could hide a
                // reaching extraction gap behind inherited paths (#10522).
                let Some(config) =
                    super::tsconfig::strip_jsonc(&text)
                        .ok()
                        .and_then(|normalized| {
                            serde_json::from_str::<serde_json::Value>(&normalized).ok()
                        })
                else {
                    return ConfigHiding::everywhere();
                };
                if !config.is_object() {
                    return ConfigHiding::everywhere();
                }
                let mut pending = vec![&config];
                let mut resolves = false;
                while let Some(value) = pending.pop() {
                    match value {
                        serde_json::Value::Object(entries) => {
                            for (key, child) in entries {
                                // `baseUrl` and `rootDirs` can redirect imports
                                // even when a root alias map loaded successfully.
                                if matches!(key.as_str(), "baseUrl" | "rootDirs") {
                                    return ConfigHiding::everywhere();
                                }
                                if key == "paths" {
                                    resolves = true;
                                }
                                pending.push(child);
                            }
                        }
                        serde_json::Value::Array(items) => pending.extend(items),
                        _ => {}
                    }
                }
                resolves |= extends_may_remap(&config, root, &dir)
                    || references_leave_the_scan(&config, &dir, root);
                // Only the config the alias map was compiled from, and the
                // bases it followed, are visible. A sibling such as
                // `tsconfig.spec.json`, or the unselected `jsconfig.json`,
                // can remap resolution without the map knowing (#12760).
                // An inherited `baseUrl` is the exception: it resolves bare
                // specifiers no key matches, which the map does not model.
                let loaded_root = depth == 0
                    && alias_map
                        .is_some_and(|map| map.models_config(&path) && !map.base_url_in_effect());
                if resolves && !loaded_root {
                    if depth == 0 {
                        return ConfigHiding::everywhere();
                    }
                    let relative = dir
                        .strip_prefix(root)
                        .ok()
                        .map(|rel| rel.to_string_lossy().replace('\\', "/"));
                    match relative {
                        Some(rel) if !rel.is_empty() => {
                            if !hiding.dirs.contains(&rel) {
                                hiding.dirs.push(rel);
                            }
                        }
                        _ => return ConfigHiding::everywhere(),
                    }
                }
            }
        }
    }
    hiding
}

/// Whether a JSONC tsconfig declares `paths`, `baseUrl` or `rootDirs` anywhere.
fn declares_resolution_remap(config: &serde_json::Value) -> bool {
    let mut pending = vec![config];
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::Object(entries) => {
                for (key, child) in entries {
                    if matches!(key.as_str(), "paths" | "baseUrl" | "rootDirs") {
                        return true;
                    }
                    pending.push(child);
                }
            }
            serde_json::Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    false
}

fn read_tsconfig(root: &Path, path: &Path) -> Option<serde_json::Value> {
    let text = super::bounded_read::read_config_capped(root, path).ok()?;
    let normalized = super::tsconfig::strip_jsonc(&text).ok()?;
    serde_json::from_str(&normalized).ok()
}

/// Top-level `"extends"` entries as specifiers; `None` when malformed.
fn extends_specifiers(config: &serde_json::Value) -> Option<Vec<&str>> {
    match config.get("extends") {
        None => Some(Vec::new()),
        Some(serde_json::Value::String(spec)) => Some(vec![spec.as_str()]),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str())
            .collect::<Option<Vec<_>>>(),
        Some(_) => None,
    }
}

/// Whether the `extends` chain of `config` (in `dir`) could remap resolution.
/// A package base config (`@scope/tsconfig`) can carry `paths`, so it keeps
/// the gap; a workspace-relative chain is followed and only a chain that
/// declares `paths`, `baseUrl` or `rootDirs`, or cannot be read, does.
fn extends_may_remap(config: &serde_json::Value, root: &Path, dir: &Path) -> bool {
    const MAX_CHAIN: usize = 8;
    let mut pending: Vec<(serde_json::Value, std::path::PathBuf, usize)> =
        vec![(config.clone(), dir.to_path_buf(), 0)];
    while let Some((current, current_dir, chain)) = pending.pop() {
        let Some(specs) = extends_specifiers(&current) else {
            return true;
        };
        for spec in specs {
            if !spec.starts_with('.') || chain >= MAX_CHAIN {
                return true;
            }
            let base = current_dir.join(spec);
            let mut with_json = base.clone().into_os_string();
            with_json.push(".json");
            let with_json = std::path::PathBuf::from(with_json);
            let Some(path) = [base, with_json]
                .into_iter()
                .find(|path| super::bounded_read::config_regular_file_present(root, path))
            else {
                return true;
            };
            let Some(parsed) = read_tsconfig(root, &path) else {
                return true;
            };
            if declares_resolution_remap(&parsed) {
                return true;
            }
            let next_dir = path.parent().map_or(current_dir.clone(), Path::to_path_buf);
            pending.push((parsed, next_dir, chain + 1));
        }
    }
    false
}

/// Whether a project `"references"` entry names a config this scan does not
/// visit itself (outside the root, missing, hidden or beyond the depth bound).
fn references_leave_the_scan(config: &serde_json::Value, dir: &Path, root: &Path) -> bool {
    let Some(references) = config.get("references") else {
        return false;
    };
    let Some(items) = references.as_array() else {
        return true;
    };
    items.iter().any(|item| {
        let Some(reference) = item.get("path").and_then(serde_json::Value::as_str) else {
            return true;
        };
        let target = dir.join(reference);
        let file = if target.is_dir() {
            target.join("tsconfig.json")
        } else {
            target
        };
        let Ok(relative) = file.strip_prefix(root) else {
            return true;
        };
        // Lexically resolve `..` (`packages/a/../b`); climbing above the root
        // leaves the scan.
        let mut components: Vec<String> = Vec::new();
        for part in relative.components() {
            match part {
                // The guard pops: `..` with nothing left climbs above the root.
                std::path::Component::ParentDir if components.pop().is_none() => return true,
                std::path::Component::ParentDir => {}
                std::path::Component::Normal(name) => {
                    components.push(name.to_string_lossy().into_owned());
                }
                _ => {}
            }
        }
        let skipped = components.iter().any(|part| {
            part.starts_with('.')
                || matches!(part.as_str(), "node_modules" | "target" | "dist" | "build")
        });
        !file.is_file() || skipped || components.len() > 5
    })
}

/// Whether `text` uses an `alias` key or identifier (`resolve.alias`, `alias:`,
/// `"alias"`, `alias({...})`). A hyphenated name such as the lint rule
/// `typescript/no-this-alias` is not a resolution alias.
fn mentions_alias_key(text: &str) -> bool {
    text.match_indices("alias").any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(|prev| {
            crate::analysis::is_name_letter(prev) || matches!(prev, '_' | '$' | '-')
        })
    })
}

/// Whether `text` names Jest's `resolver` (a key or `--resolver`) or a Vite
/// plugin's `resolveId`. A longer name such as `eslint-import-resolver-node`
/// is a package.
fn names_custom_resolver(text: &str) -> bool {
    let joins = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$' | '-');
    text.contains("--resolver")
        || text.contains("resolveId")
        || text.match_indices("resolver").any(|(at, word)| {
            !text[..at].ends_with(joins) && !text[at + word.len()..].starts_with(joins)
        })
}

/// Build, transpile and test-runner configs that can alias module names.
pub(super) fn is_tool_config(name: &str) -> bool {
    [
        "babel.config",
        ".babelrc",
        ".swcrc",
        "vite.config",
        "vitest.config",
        "jest.config",
        "webpack.config",
        "rollup.config",
        "rspack.config",
        "tsup.config",
        "nuxt.config",
        "next.config",
        "svelte.config",
        "ava.config",
        ".mocharc",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

/// `dir` joined with a relative `specifier`, with `.` and `..` resolved.
/// `None` when the specifier climbs above the workspace root.
pub(super) fn join_normalized(dir: &str, specifier: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|part| !part.is_empty()).collect();
    for part in specifier.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn package_json_name(text: &str) -> Option<String> {
    let at = text.find("\"name\"")?;
    let rest = text[at + "\"name\"".len()..]
        .trim_start()
        .strip_prefix(':')?;
    let rest = rest.trim_start().strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string())
}

/// Literal module specifiers of one file, scanned from text so a file need not
/// parse. Over-collecting (a specifier inside a comment) only widens the
/// closure. `None` when the file loads modules in a way a scan cannot follow.
fn module_specifiers(source: &str) -> Option<Vec<String>> {
    if OPAQUE_LOADERS.iter().any(|loader| source.contains(loader)) {
        return None;
    }
    let mut specifiers = Vec::new();
    let bytes = source.as_bytes();
    // `from '...'`, `import '...'`: a quoted literal after the keyword.
    for keyword in ["from", "import"] {
        for (at, _) in source.match_indices(keyword) {
            if at > 0 && is_ident_byte(bytes[at - 1]) {
                continue;
            }
            let after = at + keyword.len();
            if bytes.get(after).copied().is_some_and(is_ident_byte) {
                continue;
            }
            // A static `from` / `import` specifier is never a template
            // literal; this also skips prose such as "the `from`/`to` options".
            let rest = skip_trivia(&source[after..]);
            if rest.starts_with(['\'', '"'])
                && let Some(literal) = quoted_literal(rest)
            {
                specifiers.push(literal);
            }
        }
    }
    for call in SPECIFIER_CALLS {
        for (at, _) in source.match_indices(call) {
            if at > 0 && is_call_name_byte(bytes[at - 1]) {
                continue;
            }
            let after = at + call.len();
            if bytes.get(after).copied().is_some_and(is_call_name_byte) {
                continue;
            }
            let rest = skip_trivia(&source[after..]);
            let Some(arguments) = rest.strip_prefix('(') else {
                continue;
            };
            match closed_call_literal(skip_trivia(arguments)) {
                Some(literal) => specifiers.push(literal),
                // A computed `import(name)` / `require(name)` reaches anything.
                None if matches!(call, "require" | "import") => return None,
                None => {}
            }
        }
    }
    Some(specifiers)
}

fn is_call_name_byte(byte: u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_' || byte == b'$'
}

/// `text` without leading whitespace and `/* ... */` or `// ...` comments.
fn skip_trivia(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        if let Some(rest) = text.strip_prefix("/*") {
            let Some(end) = rest.find("*/") else {
                return "";
            };
            text = &rest[end + 2..];
        } else if let Some(rest) = text.strip_prefix("//") {
            text = rest.split_once('\n').map_or("", |(_, after)| after);
        } else {
            return text;
        }
    }
}

fn is_ident_byte(byte: u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii())
        || byte == b'_'
        || byte == b'$'
        || byte == b'.'
}

/// The literal that is the whole first argument: its closing quote must be
/// followed by `)` or `,`. `'./dir/' + name` is computed, not a fixed path.
fn closed_call_literal(text: &str) -> Option<String> {
    let literal = quoted_literal(text)?;
    let tail = skip_trivia(&text[literal.len() + 2..]);
    (tail.starts_with(')') || tail.starts_with(',')).then_some(literal)
}

fn quoted_literal(text: &str) -> Option<String> {
    let quote = text
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let rest = &text[1..];
    let end = rest.find(quote)?;
    let literal = &rest[..end];
    // A template with substitutions is computed, not a fixed specifier.
    (!literal.contains("${")).then(|| literal.to_string())
}

#[cfg(test)]
mod tests;
