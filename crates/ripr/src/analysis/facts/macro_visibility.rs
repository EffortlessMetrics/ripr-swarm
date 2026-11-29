//! Which `macro_rules!` definitions a file sees from other files (#6925).
//!
//! The test-generator expander reads one file. A table whose generator is
//! defined in `tests/macros.rs` and invoked in `tests/cases.rs` needs that
//! definition spliced in front of `cases.rs`. Rust's textual scope gives
//! two routes, and this module resolves exactly those:
//!
//! - `#[macro_use] mod name;` in the file: the macros `name`'s file defines
//!   (and the macros of its own `#[macro_use]` modules) are in scope;
//! - the file is a child module `mod name;` of a parent that defines the
//!   macro (or imports it with `#[macro_use]`) before that declaration.
//!
//! Anything else resolves to nothing, which leaves the invocation
//! unexpanded: an unresolved or ambiguous module declaration (a `#[path]`,
//! another `cfg`, no file, several candidate files, several parents) never
//! guesses.
//!
//! A third route is a `#[macro_export]` macro named by path (#10298): the
//! file spells `use crate::name;` and exactly one definition of `name` exists
//! in the file's crate, plain `#[macro_export]`, with nothing else in the
//! crate able to define or export a macro of that name. Cross-crate paths,
//! renamed, nested and glob imports and `include!` are out of scope.

use crate::analysis::sync_memo::SyncMemo;
use crate::analysis::syntax::{
    ImportedMacros, MacroScope, first_macro_call, generator_calls, macro_scope,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

#[cfg(test)]
mod declaration_tests;
#[cfg(test)]
mod prefilter_tests;

#[cfg(test)]
thread_local! {
    /// Test-only count of `macro_scope` parses `MacroVisibility::scope` ran
    /// on this thread, so a test can assert the lookups do not re-parse.
    static SCOPE_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Child modules followed through `#[macro_use]` and parents followed
/// upward. A deeper chain is refused.
const MAX_DEPTH: usize = 4;
/// Imported definitions one file may carry; beyond it the file gets none.
const MAX_IMPORTED_BYTES: usize = 64 * 1024;
/// Parent steps followed to find a file's crate root.
const CRATE_ROOT_DEPTH: usize = 8;
/// Directory names whose `.rs` files are crate roots of their own.
const ROOT_DIRECTORIES: [&str; 3] = ["tests", "benches", "examples"];

#[derive(Debug, Default)]
pub(crate) struct MacroVisibility {
    sources: BTreeMap<PathBuf, Arc<str>>,
    /// Names of macros whose definition mentions a test; a file that never
    /// spells one of them followed by `!` needs nothing resolved.
    generators: BTreeSet<String>,
    scopes: SyncMemo<BTreeMap<PathBuf, Option<Arc<MacroScope>>>>,
    /// Module name to the files that declare it with a `#[path]` or another
    /// attribute (the first two found suffice); each name is resolved on
    /// first ask, parsing only the files whose text can spell such a
    /// declaration.
    attributed: SyncMemo<BTreeMap<String, Arc<Vec<PathBuf>>>>,
    /// File name to the files (the first two found suffice) whose text
    /// spells it as the end of a string next to `path`, so a
    /// `#[path = "tool.rs"] mod other;` may mount it under another name.
    path_mounts: SyncMemo<BTreeMap<String, Arc<Vec<PathBuf>>>>,
    /// Generator name to every file that defines a macro of that name, with
    /// the definition when it is a plain `#[macro_export]`; files that spell
    /// `macro_export` somewhere unlisted. Built on first use.
    exports: OnceLock<ExportIndex>,
    /// Whether a call inside a function of the file's own top level counts as
    /// reached by that file's `use crate::name;` (assertion wrappers, #12886).
    /// The test-generator expander calls at item position and keeps `false`.
    fn_nested_calls: bool,
    /// Crate roots the manifests name with `path = ...` (#10298), read like
    /// the layout roots in `tests/` or `src/bin/`.
    declared_roots: BTreeSet<PathBuf>,
}

#[derive(Debug, Default)]
struct ExportIndex {
    definitions: BTreeMap<String, Vec<(PathBuf, Option<String>)>>,
    opaque: BTreeSet<PathBuf>,
}

/// Scopes already derived this run, keyed by the identity of the source
/// allocation. The facts pass and the classifier each build a resolver over
/// the same index, and a resolver (or a clone of one) starts with an empty
/// memo, so every file was parsed again for each (about three parses of 1,700
/// files on servo, 62% of the bytes a cold pilot parsed). An entry is valid
/// only while its `Weak` still upgrades to the same allocation, so a freed and
/// reused address cannot return another file's scope and nothing here keeps a
/// source alive.
type SharedScopes = HashMap<usize, (Weak<str>, Option<Arc<MacroScope>>)>;
const SHARED_SCOPE_ENTRIES: usize = 16_384;
static SHARED_SCOPES: Mutex<Option<SharedScopes>> = Mutex::new(None);

fn shared_scope(source: &Arc<str>) -> Option<Arc<MacroScope>> {
    let key = Arc::as_ptr(source).cast::<u8>() as usize;
    {
        let guard = lock_shared_scopes();
        if let Some((weak, scope)) = guard.as_ref().and_then(|map| map.get(&key))
            && weak
                .upgrade()
                .is_some_and(|live| Arc::ptr_eq(&live, source))
        {
            return scope.clone();
        }
    }
    #[cfg(test)]
    SCOPE_PARSES.with(|parses| parses.set(parses.get() + 1));
    let scope = macro_scope(source).map(Arc::new);
    let mut guard = lock_shared_scopes();
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() >= SHARED_SCOPE_ENTRIES {
        map.retain(|_, (weak, _)| weak.strong_count() > 0);
        if map.len() >= SHARED_SCOPE_ENTRIES {
            map.clear();
        }
    }
    map.insert(key, (Arc::downgrade(source), scope.clone()));
    scope
}

/// The cache holds only derived data that a miss re-derives, so a panic
/// elsewhere while the lock was held leaves nothing to repair: recover the
/// guard instead of silently disabling sharing for the rest of the process.
fn lock_shared_scopes() -> std::sync::MutexGuard<'static, Option<SharedScopes>> {
    SHARED_SCOPES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Clone for MacroVisibility {
    fn clone(&self) -> Self {
        Self {
            sources: self.sources.clone(),
            generators: self.generators.clone(),
            scopes: SyncMemo::default(),
            attributed: SyncMemo::default(),
            path_mounts: SyncMemo::default(),
            exports: OnceLock::new(),
            fn_nested_calls: self.fn_nested_calls,
            declared_roots: self.declared_roots.clone(),
        }
    }
}

/// Whether `source` could contain a call `name!` of one of `names`. A
/// superset of what `first_macro_call` finds, so a `false` skips its parse
/// without changing the answer: the name at identifier boundaries, followed
/// by `!`, or by `/` for a comment before the `!`, past any whitespace. Any
/// non-ASCII byte next to the name counts as a maybe, since the lexer reads
/// some Unicode characters (U+200E, U+0085, ...) as whitespace there.
fn may_call_generator(source: &str, names: &BTreeSet<String>) -> bool {
    let bytes = source.as_bytes();
    let is_ident = |byte: u8| byte == b'_' || byte.is_ascii_alphanumeric();
    names.iter().any(|name| {
        // Raw names can overlap in a token tree: `r#ar#r#r!` contains
        // a rejected spelling inside `r#ar` and then the token `r#r`.
        // The `r#` prefix cannot overlap itself, so scan each prefix and
        // check the full name without losing the later token.
        let needle = if name.starts_with("r#") {
            "r#"
        } else {
            name.as_str()
        };
        source.match_indices(needle).any(|(start, _)| {
            if !source[start..].starts_with(name) {
                return false;
            }
            if start > 0 && is_ident(bytes[start - 1]) {
                return false;
            }
            let rest = &source[start + name.len()..];
            let Some(next) = rest.bytes().find(|byte| !byte.is_ascii_whitespace()) else {
                return false;
            };
            // `next` begins an identifier when the name was only a prefix.
            next == b'!' || next == b'/' || next >= 0x80
        })
    })
}

/// ASCII whitespace as the lexer reads it: `is_ascii_whitespace` plus the
/// vertical tab.
fn is_lexer_whitespace(c: char) -> bool {
    c.is_ascii_whitespace() || c == '\u{b}'
}

/// Whether `source` could declare an out-of-line module `name` (`mod name;`),
/// with an attribute in front of it when `attributed`. A superset of what
/// `macro_scope` lists, so a `false` skips its parse without changing the
/// answer: the name at identifier boundaries, behind `mod` past any
/// whitespace. A comment (`/` or a `//` line in the gap) or a non-ASCII byte
/// counts as a maybe, and so does a `r#` prefix on the name. An attributed
/// declaration also needs the `]` of its attribute (past an optional `pub`
/// visibility) before the `mod`.
fn may_declare_module_named(source: &str, name: &str, attributed: bool) -> bool {
    let bytes = source.as_bytes();
    let is_ident = |byte: u8| byte == b'_' || byte.is_ascii_alphanumeric();
    if name.is_empty() {
        return true;
    }
    source.match_indices(name).any(|(start, _)| {
        if start > 0 && is_ident(bytes[start - 1]) {
            return false;
        }
        if bytes
            .get(start + name.len())
            .is_some_and(|&byte| is_ident(byte))
        {
            return false;
        }
        let mut head = start;
        if source[..head].ends_with("r#") {
            head -= 2;
        }
        let before = source[..head].trim_end_matches(is_lexer_whitespace);
        let own_line = source[..head]
            .rsplit('\n')
            .next()
            .is_some_and(|line| line.chars().all(is_lexer_whitespace));
        if ends_in_comment_or_unicode(before, own_line) {
            return true;
        }
        let Some(item) = before.strip_suffix("mod") else {
            return false;
        };
        if item.as_bytes().last().is_some_and(|&byte| is_ident(byte)) {
            return false;
        }
        !attributed || may_follow_attribute(item)
    })
}

/// `text` (trailing whitespace trimmed) ends in a block comment or a
/// non-ASCII byte that the lexer may read as whitespace, or, when `own_line`,
/// its last line holds a line comment (which only a name on a line of its own
/// can follow; a name on the same line sits inside that comment).
fn ends_in_comment_or_unicode(text: &str, own_line: bool) -> bool {
    match text.as_bytes().last() {
        None => false,
        Some(&last) if last >= 0x80 => true,
        Some(_) if text.ends_with("*/") => true,
        Some(_) => own_line && text.rsplit('\n').next().unwrap_or(text).contains("//"),
    }
}

/// Whether the text in front of a `mod` keyword can carry an attribute that
/// `macro_scope` does not tolerate (see `module_attributes`): behind an
/// optional `pub` or `pub(..)` visibility, a run of `#[..]` attributes that
/// are not all a bare `macro_use`, `cfg(test)`, `allow(..)`, `warn(..)`,
/// `deny(..)` or `doc..`. A comment, a non-ASCII byte, a keyword or an
/// attribute this does not model is a maybe.
fn may_follow_attribute(item: &str) -> bool {
    let mut item = item.trim_end_matches(is_lexer_whitespace);
    if ends_in_comment_or_unicode(item, true) || item.ends_with("unsafe") {
        return true;
    }
    if item.ends_with(')') {
        // Only a plain `pub(<path>)` is modelled; a comment, quote or paren
        // inside or around it is a maybe.
        let Some(open) = item.rfind('(') else {
            return true;
        };
        let body = &item[open + 1..item.len() - 1];
        if body
            .bytes()
            .any(|b| matches!(b, b'/' | b'(' | b')' | b'"' | b'\'') || b >= 0x80)
        {
            return true;
        }
        let visibility = item[..open].trim_end_matches(is_lexer_whitespace);
        let Some(rest) = visibility.strip_suffix("pub") else {
            return true;
        };
        item = rest;
    } else if let Some(rest) = item.strip_suffix("pub") {
        item = rest;
    }
    loop {
        item = item.trim_end_matches(is_lexer_whitespace);
        if ends_in_comment_or_unicode(item, true) {
            return true;
        }
        if !item.ends_with(']') {
            return false;
        }
        let Some(open) = item.rfind("#[") else {
            return true;
        };
        let content: String = item[open + 2..item.len() - 1]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let tolerated = !content.contains(['[', ']', '"', '\'', '#', '/'])
            && (content == "macro_use"
                || content == "cfg(test)"
                || ["allow(", "warn(", "deny(", "doc"]
                    .iter()
                    .any(|prefix| content.starts_with(prefix)));
        if !tolerated {
            return true;
        }
        item = &item[..open];
    }
}

impl MacroVisibility {
    pub(crate) fn new(files: impl Iterator<Item = (PathBuf, Arc<str>)>) -> Self {
        Self::with_generator_marker(files, "test")
    }

    /// A resolver whose "generators" are the macros whose definition mentions
    /// `assert`: the assertion-forwarding wrappers a test may call from
    /// another file (#12886). Same resolution routes, same refusals.
    pub(crate) fn for_assertion_wrappers(files: impl Iterator<Item = (PathBuf, Arc<str>)>) -> Self {
        Self {
            fn_nested_calls: true,
            ..Self::with_generator_marker(files, "assert")
        }
    }

    fn with_generator_marker(
        files: impl Iterator<Item = (PathBuf, Arc<str>)>,
        marker: &str,
    ) -> Self {
        use rayon::prelude::*;
        let sources: BTreeMap<PathBuf, Arc<str>> = files.collect();
        // Each candidate's scope parse is independent and the result is a
        // name set, so the scan runs on the rayon pool; the union is
        // order-free and `shared_scope` is already a shared, locked memo.
        let candidates: Vec<&Arc<str>> = sources
            .values()
            .filter(|source| source.contains("macro_rules") && source.contains(marker))
            .collect();
        let names_of = |mut acc: BTreeSet<String>, source: &&Arc<str>| {
            if let Some(scope) = shared_scope(source) {
                acc.extend(
                    scope
                        .macros
                        .iter()
                        .filter(|scoped| scoped.text.contains(marker))
                        .map(|scoped| scoped.name.clone()),
                );
            }
            acc
        };
        // The assertion-wrapper resolver is built lazily inside a classify
        // worker, under a `OnceLock`; nested rayon work there could steal a
        // sibling probe that waits on the same lock. Scan it in line.
        let generators: BTreeSet<String> = if marker == "assert" {
            candidates.iter().fold(BTreeSet::new(), names_of)
        } else {
            candidates.par_iter().fold(BTreeSet::new, names_of).reduce(
                BTreeSet::new,
                |mut left, right| {
                    left.extend(right);
                    left
                },
            )
        };
        Self {
            sources,
            generators,
            scopes: SyncMemo::default(),
            attributed: SyncMemo::default(),
            path_mounts: SyncMemo::default(),
            exports: OnceLock::new(),
            fn_nested_calls: false,
            declared_roots: BTreeSet::new(),
        }
    }

    /// The same resolver, also reading `roots` (workspace-relative, as the
    /// manifests name them with `path = ...`) as crate roots (#10298).
    pub(crate) fn with_declared_roots(mut self, roots: BTreeSet<PathBuf>) -> Self {
        self.declared_roots = roots;
        self
    }

    /// The `macro_rules!` items `file` sees from other files, or nothing.
    pub(crate) fn imported_macros(&self, file: &Path) -> ImportedMacros {
        self.imported_macros_with_parser(file, first_macro_call)
    }

    fn imported_macros_with_parser(
        &self,
        file: &Path,
        find_first_call: impl FnOnce(&str, &BTreeSet<String>) -> Option<usize>,
    ) -> ImportedMacros {
        let Some(source) = self.sources.get(file) else {
            return ImportedMacros::default();
        };
        // first_macro_call already rejects absent name substrings. This
        // stronger gate also avoids parsing incidental hits such as `at`
        // or `t_` when the generator is `t`; the parser still decides maybes.
        if !may_call_generator(source, &self.generators) {
            return ImportedMacros::default();
        }
        // A `#[macro_use]` module declared after the first call is not in
        // scope at it.
        let Some(first_call) = find_first_call(source, &self.generators) else {
            return ImportedMacros::default();
        };
        self.resolve_imported_macros(file, source, first_call)
    }

    fn resolve_imported_macros(
        &self,
        file: &Path,
        source: &str,
        first_call: usize,
    ) -> ImportedMacros {
        let mut walk = Walk::default();
        let Some(own) = self.scope(file).filter(|scope| !scope.opaque) else {
            return ImportedMacros::default();
        };
        self.collect_inherited(file, 0, &mut walk);
        self.collect_imports(file, first_call, 0, &mut walk);
        let mut path_imports = Vec::new();
        let mut blanked_prefixes = Vec::new();
        let calls = generator_calls(source, &self.generators).unwrap_or_default();
        let local: BTreeSet<&str> = own.macros.iter().map(|m| m.name.as_str()).collect();
        let imported_by_use: BTreeSet<&str> = own
            .uses
            .iter()
            .flat_map(|import| import.names.iter().map(String::as_str))
            .collect();
        for (name, calls) in &calls {
            let by_use = imported_by_use.contains(name.as_str());
            // A bare call with no `use` could be a glob import or an
            // extern-crate macro; the splice would shadow it. A file that
            // defines the name itself is not importing it.
            let usable = if by_use {
                if self.fn_nested_calls {
                    !calls.nested_in_module
                } else {
                    !calls.nested_bare
                }
            } else {
                !calls.bare && !calls.crate_prefixes.is_empty()
            };
            if !usable || local.contains(name.as_str()) {
                continue;
            }
            // An import that does not resolve stays in the file, so the
            // expander refuses that one name; the others are unaffected.
            if let Some(text) = self.exported_definition(file, name) {
                walk.out.push(text);
                if by_use {
                    path_imports.push(name.clone());
                }
                blanked_prefixes.extend(calls.crate_prefixes.iter().copied());
            }
        }
        if walk.refused {
            return ImportedMacros::default();
        }
        let mut seen = BTreeSet::new();
        walk.out.retain(|text| seen.insert(text.clone()));
        let definitions = walk.out.join(" ");
        if definitions.len() > MAX_IMPORTED_BYTES {
            return ImportedMacros::default();
        }
        ImportedMacros {
            definitions,
            path_imports,
            blanked_prefixes,
        }
    }

    #[cfg(test)]
    fn imported_definitions(&self, file: &Path) -> String {
        self.imported_macros(file).definitions
    }

    /// The flattened definition `crate::name` names in `file`'s crate, when
    /// exactly one macro of that name exists there and it is a plain
    /// `#[macro_export]`. A file whose crate cannot be determined, or that
    /// might belong to it, refuses.
    fn exported_definition(&self, file: &Path, name: &str) -> Option<String> {
        let root = self.crate_root(file)?;
        let index = self.export_index();
        let same_crate = |candidate: &Path| {
            candidate == file || self.crate_root(candidate).is_none_or(|other| other == root)
        };
        if index.opaque.iter().any(|candidate| same_crate(candidate)) {
            return None;
        }
        let mut here = index
            .definitions
            .get(name)?
            .iter()
            .filter(|(candidate, _)| same_crate(candidate));
        let (definer, definition) = here.next()?;
        if here.next().is_some() {
            return None;
        }
        // The definer must be known to belong to the crate: a `cfg`'d, `path`
        // or undeclared module may not be compiled at all.
        (self.crate_root(definer).as_ref() == Some(&root))
            .then(|| definition.clone())
            .flatten()
    }

    /// The crate root file `file` belongs to, following unique `mod`
    /// declarations upward.
    fn crate_root(&self, file: &Path) -> Option<PathBuf> {
        let mut current = file.to_path_buf();
        for _ in 0..=CRATE_ROOT_DEPTH {
            // A manifest-named root is a crate of its own; one that a file
            // may also declare as a module is compiled in two crates, whose
            // macros differ, so its crate is unknown.
            if self.declared_roots.contains(&current) {
                return (!self.may_be_declared(&current)).then_some(current);
            }
            // A declaration decides first: `src/commands/build.rs` declared
            // by `mod build;` is a module, not a crate root.
            match self.parent(&current) {
                Some((parent, _)) => current = parent,
                // No unique parent is not proof of a root: an ambiguous
                // or attributed declaration leaves ownership unknown.
                None if self.is_crate_root(&current) && !self.may_be_declared(&current) => {
                    return Some(current);
                }
                None => return None,
            }
        }
        None
    }

    /// A root file nothing declares: `lib.rs`, `main.rs`, `build.rs` (not
    /// inside a `src` tree, where it is a module), a file directly in
    /// `tests`, `benches`, `examples` or `src/bin`, or a target a manifest
    /// names with `path = ...`.
    fn is_crate_root(&self, file: &Path) -> bool {
        if self.declared_roots.contains(file) {
            return true;
        }
        match file.file_name().and_then(|name| name.to_str()) {
            // `src/lib.rs`, `src/main.rs` and `src/bin/<name>/main.rs`; a
            // `lib.rs` deeper in a tree is a module that `mod lib;` names.
            Some("lib.rs" | "main.rs")
                if file.parent().is_some_and(|directory| {
                    directory.file_name().is_some_and(|name| name == "src")
                        || directory
                            .parent()
                            .and_then(Path::file_name)
                            .is_some_and(|name| name == "bin")
                }) =>
            {
                true
            }
            // `src/bin/build.rs` is a binary (Cargo needs an explicit
            // `[[bin]]` name for it, since `build` is reserved).
            Some("build.rs") => {
                file.parent().is_some_and(is_root_directory)
                    || !file
                        .ancestors()
                        .skip(1)
                        .any(|directory| directory.file_name().is_some_and(|name| name == "src"))
            }
            _ => file.parent().is_some_and(is_root_directory),
        }
    }

    fn export_index(&self) -> &ExportIndex {
        self.exports.get_or_init(|| {
            let mut index = ExportIndex::default();
            for path in self.sources.keys() {
                if !self
                    .sources
                    .get(path)
                    .is_some_and(|source| source.contains("macro_rules"))
                {
                    continue;
                }
                let Some(scope) = self.scope(path) else {
                    continue;
                };
                if scope.export_opaque {
                    index.opaque.insert(path.clone());
                }
                for scoped in scope
                    .macros
                    .iter()
                    .filter(|scoped| self.generators.contains(&scoped.name))
                {
                    index
                        .definitions
                        .entry(scoped.name.clone())
                        .or_default()
                        .push((path.clone(), scoped.exported.then(|| scoped.text.clone())));
                }
            }
            index
        })
    }

    fn scope(&self, file: &Path) -> Option<Arc<MacroScope>> {
        let cached = self.scopes.borrow().get(file).cloned();
        if let Some(cached) = cached {
            return cached;
        }
        let scope = self.sources.get(file).and_then(shared_scope);
        self.scopes
            .borrow()
            .insert(file.to_path_buf(), scope.clone());
        scope
    }

    /// The `#[macro_use]` modules of `file` declared before byte `before`,
    /// with the definitions their files make visible.
    fn collect_imports(&self, file: &Path, before: usize, depth: usize, walk: &mut Walk) {
        if depth > MAX_DEPTH {
            walk.refused = true;
            return;
        }
        let Some(scope) = self.scope(file) else {
            walk.refused = true;
            return;
        };
        walk.active.insert(file.to_path_buf());
        for module in scope
            .modules
            .iter()
            .filter(|module| module.macro_use && module.offset < before)
        {
            // A `#[macro_use]` module that is not resolved could define a
            // macro that shadows the one that is.
            let child = module
                .plain
                .then(|| self.child_file(file, &module.name))
                .flatten();
            let child_scope = child.as_ref().and_then(|child| self.scope(child));
            let (Some(child), Some(child_scope)) = (child, child_scope) else {
                walk.refused = true;
                continue;
            };
            if child_scope.opaque {
                walk.refused = true;
            }
            // A module that is still being walked is a cycle through the
            // anchor alternatives, not a program rustc accepts; one already
            // finished is reused.
            if walk.active.contains(&child) {
                walk.refused = true;
                continue;
            }
            if !walk.visited.insert(child.clone()) {
                continue;
            }
            walk.out
                .extend(child_scope.macros.iter().map(|scoped| scoped.text.clone()));
            self.collect_imports(&child, usize::MAX, depth + 1, walk);
        }
        walk.active.remove(file);
    }

    /// Definitions a parent makes visible to `file` through the position of
    /// its `mod` declaration, then the parent's own inheritance.
    fn collect_inherited(&self, file: &Path, depth: usize, walk: &mut Walk) {
        let Some((parent, offset)) = self.parent(file) else {
            return;
        };
        // A manifest-named root that a module also declares sees the
        // parent's macros only in that other crate.
        if self.declared_roots.contains(file) {
            walk.refused = true;
            return;
        }
        if depth >= MAX_DEPTH {
            walk.refused = true;
            return;
        }
        if !walk.visited.insert(parent.clone()) {
            walk.refused = true;
            return;
        }
        let Some(scope) = self.scope(&parent) else {
            walk.refused = true;
            return;
        };
        if scope.opaque {
            walk.refused = true;
        }
        walk.out.extend(
            scope
                .macros
                .iter()
                .filter(|scoped| scoped.offset < offset)
                .map(|scoped| scoped.text.clone()),
        );
        self.collect_imports(&parent, offset, depth + 1, walk);
        self.collect_inherited(&parent, depth + 1, walk);
    }

    /// The unique file whose top-level `mod name;` resolves to `file`, and
    /// the byte offset of that declaration.
    fn parent(&self, file: &Path) -> Option<(PathBuf, usize)> {
        let (name, location) = module_identity(file)?;
        let mut found = Vec::new();
        for candidate in self.declarer_candidates(&location) {
            if candidate == file {
                continue;
            }
            // A file that cannot spell `mod name` declares nothing: skip its
            // parse.
            let Some(source) = self.sources.get(&candidate) else {
                continue;
            };
            if !may_declare_module_named(source, &name, false) {
                continue;
            }
            let Some(scope) = self.scope(&candidate) else {
                continue;
            };
            let declares = scope.modules.iter().find(|module| {
                module.name == name
                    && module.plain
                    && self.child_file(&candidate, &module.name).as_deref() == Some(file)
            });
            if let Some(module) = declares {
                found.push((candidate, module.offset));
            }
        }
        // A `#[path]` or cfg'd declaration of the name anywhere can include
        // the same file in another crate, where the macros differ.
        let other_declaration = self.attributed_elsewhere(&name, file);
        (found.len() == 1 && !other_declaration).then(|| found.remove(0))
    }

    /// Whether a file other than `file` declares module `name` with a
    /// `#[path]` or another attribute. Only files whose text can spell such a
    /// declaration are parsed, and the scan stops at the second confirmed
    /// declarer: two distinct files always include one that is not `file`.
    /// Each name is answered once per run.
    fn attributed_elsewhere(&self, name: &str, file: &Path) -> bool {
        let cached = self.attributed.borrow().get(name).cloned();
        let declarers = cached.unwrap_or_else(|| {
            let mut found = Vec::new();
            for (path, source) in &self.sources {
                if !may_declare_module_named(source, name, true) {
                    continue;
                }
                let Some(scope) = self.scope(path) else {
                    continue;
                };
                if scope
                    .modules
                    .iter()
                    .any(|module| !module.plain && module.name == name)
                {
                    found.push(path.clone());
                    if found.len() == 2 {
                        break;
                    }
                }
            }
            let found = Arc::new(found);
            self.attributed
                .borrow()
                .insert(name.to_string(), found.clone());
            found
        });
        declarers.iter().any(|candidate| candidate != file)
    }

    /// Whether a file other than `file` may name it in a `#[path]`
    /// attribute, under any module name (see `may_mount_file_named`). A
    /// superset of the real mounts, read without parsing. Each file name is
    /// answered once per run.
    fn path_mounted_elsewhere(&self, file: &Path) -> bool {
        let Some(file_name) = file.file_name().and_then(|name| name.to_str()) else {
            return true;
        };
        let cached = self.path_mounts.borrow().get(file_name).cloned();
        let mounts = cached.unwrap_or_else(|| {
            let mut found = Vec::new();
            for (path, source) in &self.sources {
                if source.contains("path") && may_mount_file_named(source, file_name) {
                    found.push(path.clone());
                    if found.len() == 2 {
                        break;
                    }
                }
            }
            let found = Arc::new(found);
            self.path_mounts
                .borrow()
                .insert(file_name.to_string(), found.clone());
            found
        });
        mounts.iter().any(|candidate| candidate != file)
    }

    /// Files whose `mod name;` could resolve into `location`.
    fn declarer_candidates(&self, location: &Path) -> Vec<PathBuf> {
        let mut candidates = BTreeSet::new();
        for root in ["mod.rs", "lib.rs", "main.rs"] {
            candidates.insert(location.join(root));
        }
        if is_root_directory(location) {
            for path in self.sources.keys() {
                if path.parent() == Some(location) {
                    candidates.insert(path.clone());
                }
            }
        }
        // A manifest-named root declares its children beside it too, and so
        // can the package's build script that sits beside it.
        let named_roots_here: Vec<PathBuf> = self
            .declared_roots
            .iter()
            .filter(|root| root.parent() == Some(location))
            .cloned()
            .collect();
        if !named_roots_here.is_empty() {
            candidates.insert(location.join("build.rs"));
        }
        candidates.extend(named_roots_here);
        if let (Some(grandparent), Some(name)) = (location.parent(), location.file_name()) {
            candidates.insert(grandparent.join(Path::new(name).with_extension("rs")));
        }
        candidates.into_iter().collect()
    }

    /// Whether some file may hold `file` as a module: another file that
    /// could hold it declares its name with a plain `mod`, whichever file
    /// that declaration resolves to, or any file declares the name with a
    /// `#[path]` or other attribute. Declarations are read, not resolved,
    /// so the answer never recurses through `child_file`. Only `false`
    /// confirms a root-directory file as a crate root.
    fn may_be_declared(&self, file: &Path) -> bool {
        // `src/bin/build.rs` or `src/bin/main.rs`, or a manifest-named
        // `lib.rs`/`main.rs`, has no module identity of its own, but a
        // sibling's `mod build;` or a `#[path]` can still name it.
        let Some((name, location)) = module_identity(file).or_else(|| {
            let directory = file.parent().filter(|directory| {
                is_root_directory(directory) || self.declared_roots.contains(file)
            })?;
            let stem = file.file_stem()?.to_str()?;
            Some((stem.to_string(), directory.to_path_buf()))
        }) else {
            return false;
        };
        if self.attributed_elsewhere(&name, file) {
            return true;
        }
        // A file directly in a root directory, or one a manifest names, is
        // confirmed as a crate root only when no `#[path]` can mount it under
        // a different name either.
        if (file.parent().is_some_and(is_root_directory) || self.declared_roots.contains(file))
            && self.path_mounted_elsewhere(file)
        {
            return true;
        }
        self.declarer_candidates(&location)
            .into_iter()
            .filter(|candidate| candidate != file)
            .any(|candidate| {
                self.sources
                    .get(&candidate)
                    .is_some_and(|source| may_declare_module_named(source, &name, false))
                    && self.scope(&candidate).is_some_and(|scope| {
                        scope
                            .modules
                            .iter()
                            .any(|module| module.plain && module.name == name)
                    })
            })
    }

    /// The one file `mod name;` in `declarer` resolves to, over every
    /// anchor the declarer could have. Zero or several candidates is
    /// unresolved.
    fn child_file(&self, declarer: &Path, name: &str) -> Option<PathBuf> {
        let directory = declarer.parent()?;
        let stem = declarer.file_stem()?.to_str()?;
        let root_like = matches!(
            declarer.file_name().and_then(|name| name.to_str()),
            Some("lib.rs" | "main.rs" | "mod.rs" | "build.rs")
        );
        // A manifest-named root reads its children beside it, like a file
        // directly in a root directory.
        let in_root_directory =
            is_root_directory(directory) || self.declared_roots.contains(declarer);
        // A file in a root directory that no module declares is a crate
        // root, whose children rustc reads only beside it (#10298). The
        // check reads declarations without resolving them, since `parent`
        // itself resolves through `child_file`.
        let crate_root_here = in_root_directory && !root_like && !self.may_be_declared(declarer);
        let mut bases = Vec::new();
        if root_like || in_root_directory {
            bases.push(directory.to_path_buf());
        }
        if !root_like && !crate_root_here {
            bases.push(directory.join(stem));
        }
        let mut found = BTreeSet::new();
        for base in bases {
            for candidate in [
                base.join(format!("{name}.rs")),
                base.join(name).join("mod.rs"),
            ] {
                if self.sources.contains_key(&candidate) {
                    found.insert(candidate);
                }
            }
        }
        (found.len() == 1)
            .then(|| found.into_iter().next())
            .flatten()
    }
}

/// Whether `source` may hold a `path = …` attribute argument that names a
/// file called `file_name`, under any module name. Comments may sit
/// between the tokens. A plain or raw string value names the file when it
/// has the file name as its last component, split at `/` or `\` (Windows
/// accepts both; elsewhere a backslash counts too, which only refuses
/// more) and compared without ASCII case, after decoding
/// escapes such as `"\x74ool.rs"`. An escape that does not decode, trivia
/// this does not skip, or a non-string value right after `#[path` (a macro
/// fragment) can name any file, so each counts as a mount.
fn may_mount_file_named(source: &str, file_name: &str) -> bool {
    let bytes = source.as_bytes();
    let is_ident = |byte: u8| byte == b'_' || byte.is_ascii_alphanumeric();
    source.match_indices("path").any(|(start, word)| {
        let end = start + word.len();
        if start > 0 && is_ident(bytes[start - 1]) {
            return false;
        }
        if bytes.get(end).is_some_and(|&byte| is_ident(byte)) {
            return false;
        }
        // Attribute argument position: `#[path`, or `path` after `(` or `,`
        // as in `cfg_attr(test, path = …)`. rustc reads the raw `r#path`
        // as the same attribute.
        let before = &source[..start];
        let before = before.strip_suffix("r#").unwrap_or(before);
        let before = before.trim_end_matches(is_lexer_whitespace);
        let direct = before.ends_with('[') || ends_in_comment_or_unicode(before, true);
        if !direct && !before.ends_with(['(', ',']) {
            return false;
        }
        let Some(after) = skip_trivia(&source[end..]) else {
            return true;
        };
        let Some(after) = after.strip_prefix('=') else {
            return false;
        };
        let Some(value) = skip_trivia(after) else {
            return true;
        };
        match string_literal_value(value) {
            // Compared without ASCII case, since a case-insensitive file
            // system (the Windows and macOS defaults) opens `Tool.rs` as
            // `tool.rs`.
            Some(Some(text)) => {
                let base = text.rsplit(['/', '\\']).next().unwrap_or(&text);
                base.eq_ignore_ascii_case(file_name)
            }
            // An escape or literal the scan cannot decode.
            Some(None) => true,
            // Not a string: a macro fragment such as `$file` after `#[path`.
            None => direct,
        }
    })
}

/// `text` past leading whitespace and comments, or `None` when a comment
/// is unterminated or a non-ASCII character (possibly whitespace) comes
/// first.
fn skip_trivia(mut text: &str) -> Option<&str> {
    loop {
        text = text.trim_start_matches(is_lexer_whitespace);
        if let Some(rest) = text.strip_prefix("//") {
            text = rest.split_once('\n').map_or("", |(_, next)| next);
        } else if text.starts_with("/*") {
            let mut depth = 0usize;
            let mut index = 0;
            let bytes = text.as_bytes();
            loop {
                match (bytes.get(index), bytes.get(index + 1)) {
                    (Some(b'/'), Some(b'*')) => {
                        depth += 1;
                        index += 2;
                    }
                    (Some(b'*'), Some(b'/')) => {
                        depth -= 1;
                        index += 2;
                        if depth == 0 {
                            break;
                        }
                    }
                    (Some(_), _) => index += 1,
                    (None, _) => return None,
                }
            }
            text = text.get(index..)?;
        } else if text.chars().next().is_some_and(|c| !c.is_ascii()) {
            return None;
        } else {
            return Some(text);
        }
    }
}

/// The value of the string literal `text` starts with: `Some(Some(value))`
/// for a raw string or a cooked one whose escapes decode, `Some(None)` for
/// an escape this does not decode or an unterminated literal, and `None`
/// when `text` does not start with a string literal.
fn string_literal_value(text: &str) -> Option<Option<Cow<'_, str>>> {
    if let Some(raw) = text.strip_prefix('r') {
        let hashes = raw.len() - raw.trim_start_matches('#').len();
        let body = raw[hashes..].strip_prefix('"')?;
        let close = format!("\"{}", "#".repeat(hashes));
        return Some(
            body.find(close.as_str())
                .map(|end| Cow::Borrowed(&body[..end])),
        );
    }
    let body = text.strip_prefix('"')?;
    let mut value = String::new();
    let mut escaped = false;
    let mut chars = body.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' if escaped => return Some(Some(Cow::Owned(value))),
            '"' => return Some(Some(Cow::Borrowed(&body[..index]))),
            '\\' => {
                escaped = true;
                match decode_escape(&mut chars) {
                    Some(Some(decoded)) => value.push(decoded),
                    Some(None) => {}
                    None => return Some(None),
                }
            }
            other => value.push(other),
        }
    }
    Some(None)
}

/// The character a cooked-string escape (after its `\`) stands for:
/// `Some(None)` for a line continuation, `None` when it is not one of the
/// escapes Rust accepts in a string literal.
fn decode_escape(chars: &mut std::str::CharIndices<'_>) -> Option<Option<char>> {
    let decoded = match chars.next()?.1 {
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        '0' => '\0',
        '\\' => '\\',
        '\'' => '\'',
        '"' => '"',
        'x' => {
            let high = chars.next()?.1.to_digit(8)?;
            let low = chars.next()?.1.to_digit(16)?;
            char::from_u32(high * 16 + low)?
        }
        'u' => {
            if chars.next()?.1 != '{' {
                return None;
            }
            let mut code = 0u32;
            let mut digits = 0;
            loop {
                match chars.next()?.1 {
                    '}' if digits > 0 => break,
                    '_' if digits > 0 => {}
                    digit => {
                        code = code.checked_mul(16)? + digit.to_digit(16)?;
                        digits += 1;
                        if digits > 6 {
                            return None;
                        }
                    }
                }
            }
            char::from_u32(code)?
        }
        '\n' => {
            // Line continuation: the newline and the whitespace after it
            // are dropped. Peek without consuming the next character.
            let mut ahead = chars.clone();
            while ahead
                .next()
                .is_some_and(|(_, c)| matches!(c, ' ' | '\t' | '\n' | '\r'))
            {
                *chars = ahead.clone();
            }
            return Some(None);
        }
        _ => return None,
    };
    Some(Some(decoded))
}

/// `tests/`, `benches/` or `examples/` of a package, or its `src/bin/`, whose
/// files are binary crate roots (#10298). A `src/tests/` is an ordinary
/// module directory, and so is a `bin/` outside `src/`.
fn is_root_directory(directory: &Path) -> bool {
    let Some(name) = directory.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let in_src = directory
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|parent| parent == "src");
    if name == "bin" {
        return in_src;
    }
    ROOT_DIRECTORIES.contains(&name) && !in_src
}

/// State of one resolution walk.
#[derive(Default)]
struct Walk {
    visited: BTreeSet<PathBuf>,
    /// Files whose imports are being walked now.
    active: BTreeSet<PathBuf>,
    out: Vec<String>,
    /// Something that could define or shadow a macro was not resolved.
    refused: bool,
}

/// The module name a file would be declared as, and the directory that
/// holds its siblings (`tests/common/mod.rs` is `common` in `tests/`).
fn module_identity(file: &Path) -> Option<(String, PathBuf)> {
    let directory = file.parent()?;
    let stem = file.file_stem()?.to_str()?;
    if matches!(
        file.file_name().and_then(|name| name.to_str()),
        Some("lib.rs" | "main.rs" | "build.rs")
    ) {
        return None;
    }
    if stem == "mod" {
        let name = directory.file_name()?.to_str()?.to_string();
        return Some((name, directory.parent()?.to_path_buf()));
    }
    Some((stem.to_string(), directory.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GENERATOR: &str = "macro_rules! t { ($n:ident) => { #[test] fn $n() {} }; }\n";

    fn visibility(files: &[(&str, &str)]) -> MacroVisibility {
        MacroVisibility::new(
            files
                .iter()
                .map(|(path, text)| (PathBuf::from(path), Arc::<str>::from(*text))),
        )
    }

    fn defines_t(text: &str) -> bool {
        text.starts_with("macro_rules! t ")
    }

    const EXPORTED: &str =
        "#[macro_export]\nmacro_rules! t { ($n:ident) => { #[test] fn $n() {} }; }\n";

    fn path_imported(files: &[(&str, &str)], file: &str) -> (String, Vec<String>) {
        let imported = visibility(files).imported_macros(Path::new(file));
        (imported.definitions, imported.path_imports)
    }

    #[test]
    fn an_exported_macro_named_by_path_resolves_in_its_crate() {
        let files = [
            ("src/lib.rs", "mod macros;\nmod cases;\n"),
            ("src/macros.rs", EXPORTED),
            ("src/cases.rs", "use crate::t;\nt!(a);\n"),
        ];
        let (definitions, path_imports) = path_imported(&files, "src/cases.rs");
        assert!(defines_t(&definitions) || definitions.contains("macro_rules! t "));
        assert_eq!(path_imports, vec!["t".to_string()]);
        // The defining file names nothing by path.
        assert_eq!(
            path_imported(&files, "src/macros.rs").1,
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_crate_path_call_resolves_without_an_import_but_a_bare_call_does_not() {
        let lib = ("src/lib.rs", "mod macros;\nmod cases;\n");
        let files = [
            lib,
            ("src/macros.rs", EXPORTED),
            ("src/cases.rs", "crate::t!(a);\ncrate :: t!(b);\n"),
        ];
        let imported = visibility(&files).imported_macros(Path::new("src/cases.rs"));
        assert!(imported.definitions.contains("macro_rules! t "));
        assert_eq!(imported.blanked_prefixes.len(), 2);
        assert!(imported.path_imports.is_empty());
        let bare = [
            lib,
            ("src/macros.rs", EXPORTED),
            ("src/cases.rs", "crate::t!(a);\nt!(b);\n"),
        ];
        assert_eq!(
            visibility(&bare).imported_macros(Path::new("src/cases.rs")),
            ImportedMacros::default()
        );
        let nested = [
            lib,
            ("src/macros.rs", EXPORTED),
            ("src/cases.rs", "fn f() { crate::t!(a); }\n"),
        ];
        assert_eq!(
            visibility(&nested).imported_macros(Path::new("src/cases.rs")),
            ImportedMacros::default()
        );
    }

    #[test]
    fn an_exported_macro_of_another_crate_is_not_a_second_definition() {
        let files = [
            ("a/src/lib.rs", "mod macros;\nmod cases;\n"),
            ("a/src/macros.rs", EXPORTED),
            ("a/src/cases.rs", "use crate::t;\nt!(a);\n"),
            ("b/src/lib.rs", "mod macros;\n"),
            ("b/src/macros.rs", EXPORTED),
        ];
        assert_eq!(
            path_imported(&files, "a/src/cases.rs").1,
            vec!["t".to_string()]
        );
    }

    #[test]
    fn a_path_import_that_is_not_exactly_one_plain_export_refuses() {
        let cases = "use crate::t;\nt!(a);\n";
        let lib = "mod macros;\nmod other;\nmod cases;\n";
        let refused = |macros: &str, other: &str| {
            let files = [
                ("src/lib.rs", lib),
                ("src/macros.rs", macros),
                ("src/other.rs", other),
                ("src/cases.rs", cases),
            ];
            path_imported(&files, "src/cases.rs")
        };
        let none = (String::new(), Vec::<String>::new());
        // A second macro of the name anywhere in the crate.
        assert_eq!(refused(EXPORTED, GENERATOR), none, "second definition");
        assert_eq!(refused(EXPORTED, EXPORTED), none, "second export");
        // Not exported: `use crate::t` cannot name it.
        assert_eq!(refused(GENERATOR, "fn f() {}\n"), none, "not exported");
        // An export the scope cannot list can define the name too.
        let hidden = "mod inner {\n    #[macro_export]\n    macro_rules! t { ($n:ident) => { #[test] fn $n() {} }; }\n}\n";
        assert_eq!(refused(EXPORTED, hidden), none, "export inside a module");
        let gated = "#[cfg(feature = \"x\")]\n#[macro_export]\nmacro_rules! t { () => {} }\n";
        assert_eq!(refused(EXPORTED, gated), none, "cfg'd export");
        let local = "#[macro_export(local_inner_macros)]\nmacro_rules! t { () => {} }\n";
        assert_eq!(refused(local, "fn f() {}\n"), none, "export with arguments");
    }

    #[test]
    fn a_path_import_needs_top_level_calls_and_a_declared_definer() {
        let lib = "mod macros;\nmod cases;\n";
        let nested = "use crate::t;\nmod tests { t!(a); }\n";
        let files = [
            ("src/lib.rs", lib),
            ("src/macros.rs", EXPORTED),
            ("src/cases.rs", nested),
        ];
        assert_eq!(
            path_imported(&files, "src/cases.rs"),
            (String::new(), Vec::new()),
            "a child module does not see the import"
        );
        let cases = "use crate::t;\nt!(a);\n";
        for declaration in [
            "#[cfg(feature = \"x\")]\nmod macros;\nmod cases;\n",
            "#[path = \"macros.rs\"]\nmod macros;\nmod cases;\n",
            "mod cases;\n",
        ] {
            let files = [
                ("src/lib.rs", declaration),
                ("src/macros.rs", EXPORTED),
                ("src/cases.rs", cases),
            ];
            assert_eq!(
                path_imported(&files, "src/cases.rs"),
                (String::new(), Vec::new()),
                "{declaration}"
            );
        }
        // `#[cfg(test)]` leaves the module plain.
        let files = [
            ("src/lib.rs", "#[cfg(test)]\nmod macros;\nmod cases;\n"),
            ("src/macros.rs", EXPORTED),
            ("src/cases.rs", cases),
        ];
        assert_eq!(
            path_imported(&files, "src/cases.rs").1,
            vec!["t".to_string()]
        );
    }

    #[test]
    fn a_nested_lib_rs_is_a_module_not_a_crate_root() {
        // `src/a/lib.rs` is declared by `mod lib;` in `src/a.rs`; `module_identity`
        // cannot name it, so the exported macro in it is not attributed to a
        // crate, and a sibling is refused rather than credited from a wrong root.
        let files = [
            ("src/lib.rs", "mod a;\n"),
            ("src/a.rs", "mod lib;\nmod cases;\n"),
            ("src/a/lib.rs", EXPORTED),
            ("src/a/cases.rs", "use crate::t;\nt!(boundary);\n"),
        ];
        let visibility = visibility(&files);
        assert!(!visibility.is_crate_root(Path::new("src/a/lib.rs")));
        assert!(visibility.is_crate_root(Path::new("src/lib.rs")));
        assert!(visibility.is_crate_root(Path::new("crates/x/src/main.rs")));
        assert!(visibility.is_crate_root(Path::new("src/bin/tool/main.rs")));
        assert_eq!(
            visibility
                .imported_macros(Path::new("src/a/cases.rs"))
                .path_imports,
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_module_file_named_like_a_root_is_not_taken_for_a_crate() {
        // `module_identity` cannot name a `build.rs` module, so its parent is
        // unknown; it must not become a crate of its own either.
        let files = [
            ("src/lib.rs", "mod commands;\nmod macros;\nmod other;\n"),
            ("src/commands/mod.rs", "mod build;\n"),
            ("src/commands/build.rs", "use crate::t;\nt!(a);\n"),
            ("src/macros.rs", EXPORTED),
            ("src/other.rs", GENERATOR),
        ];
        assert_eq!(
            path_imported(&files, "src/commands/build.rs"),
            (String::new(), Vec::new())
        );
        // A package-root build script is still a root.
        assert!(!visibility(&files).is_crate_root(Path::new("src/commands/build.rs")));
        assert!(visibility(&files).is_crate_root(Path::new("crates/x/build.rs")));
    }

    #[test]
    fn an_unresolved_path_import_does_not_withdraw_a_resolved_one() {
        let two = "#[macro_export]\nmacro_rules! u { ($n:ident) => { #[test] fn $n() {} }; }\n";
        let macros = format!("{EXPORTED}{two}");
        let other = "macro_rules! u { () => {} }\n";
        let files = [
            ("src/lib.rs", "mod macros;\nmod other;\nmod cases;\n"),
            ("src/macros.rs", macros.as_str()),
            ("src/other.rs", other),
            (
                "src/cases.rs",
                "use crate::t;\nuse crate::u;\nt!(a);\nu!(b);\n",
            ),
        ];
        // `u` has a second definition, `t` does not.
        assert_eq!(
            path_imported(&files, "src/cases.rs").1,
            vec!["t".to_string()]
        );
    }

    #[test]
    fn a_renamed_glob_cfgd_or_orphan_path_import_resolves_nothing() {
        let lib = "mod macros;\nmod cases;\n";
        for cases in [
            "use crate::t as u;\nt!(a);\n",
            "use crate::{t as u};\nt!(a);\n",
            "use crate::{t, nested::u};\nt!(a);\n",
            "pub use crate::{t, u};\nt!(a);\n",
            "use crate::*;\nt!(a);\n",
            "#[cfg(unix)]\nuse crate::t;\nt!(a);\n",
        ] {
            let files = [
                ("src/lib.rs", lib),
                ("src/macros.rs", EXPORTED),
                ("src/cases.rs", cases),
            ];
            assert_eq!(
                path_imported(&files, "src/cases.rs"),
                (String::new(), Vec::new()),
                "{cases}"
            );
        }
        // `cases.rs` that no `mod` declaration reaches has no known crate.
        let files = [
            ("src/lib.rs", "mod macros;\n"),
            ("src/macros.rs", EXPORTED),
            ("src/cases.rs", "use crate::t;\nt!(a);\n"),
        ];
        assert_eq!(
            path_imported(&files, "src/cases.rs"),
            (String::new(), Vec::new())
        );
    }

    #[test]
    fn a_group_of_exported_macros_resolves_each_member_and_keeps_the_rest() {
        let both = format!(
            "{EXPORTED}{}",
            EXPORTED.replace("macro_rules! t ", "macro_rules! u ")
        );
        let files = [
            ("src/lib.rs", "mod macros;\nmod cases;\n"),
            ("src/macros.rs", both.as_str()),
            (
                "src/cases.rs",
                "use crate::{t, helper, u};\nt!(a);\nu!(b);\n",
            ),
        ];
        let (definitions, imports) = path_imported(&files, "src/cases.rs");
        assert!(definitions.contains("macro_rules! t ") && definitions.contains("macro_rules! u "));
        assert_eq!(imports, vec!["t".to_string(), "u".to_string()]);
        // A member that does not resolve stays imported; the other is hoisted.
        let one = [
            ("src/lib.rs", "mod macros;\nmod cases;\n"),
            ("src/macros.rs", EXPORTED),
            ("src/cases.rs", "use crate::{t, u};\nt!(a);\nu!(b);\n"),
        ];
        let (definitions, imports) = path_imported(&one, "src/cases.rs");
        assert!(definitions.contains("macro_rules! t "), "{definitions}");
        assert_eq!(imports, vec!["t".to_string()]);
    }

    #[test]
    fn an_integration_test_crate_resolves_its_own_exported_macro() {
        let files = [
            ("tests/main.rs", "mod support;\nmod cases;\n"),
            ("tests/support/mod.rs", EXPORTED),
            ("tests/cases.rs", "use crate::t;\nt!(a);\n"),
            ("tests/other.rs", EXPORTED),
        ];
        // `tests/other.rs` is another test crate with its own `t`.
        assert_eq!(
            path_imported(&files, "tests/cases.rs").1,
            vec!["t".to_string()]
        );
        // A second test crate that exports the name is a different crate; a
        // module of the same crate that does is a second definition.
        let twice = [
            ("tests/main.rs", "mod support;\nmod cases;\n"),
            ("tests/support/mod.rs", EXPORTED),
            ("tests/cases.rs", "use crate::t;\nt!(a);\n"),
            ("tests/support/extra.rs", EXPORTED),
        ];
        assert_eq!(
            path_imported(&twice, "tests/cases.rs").1,
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_module_file_inherits_through_every_anchor_layout() {
        let invoke = "t!(a);\n";
        let layouts: [(&[(&str, &str)], &str); 3] = [
            // Library crate root: children beside it.
            (
                &[("src/lib.rs", "mod a;\n"), ("src/a.rs", invoke)],
                "src/a.rs",
            ),
            // A non-root module file: children under `src/a/`.
            (
                &[
                    ("src/lib.rs", "mod a;\n"),
                    ("src/a.rs", "mod b;\n"),
                    ("src/a/b.rs", invoke),
                ],
                "src/a/b.rs",
            ),
            // A `mod.rs` directory module.
            (
                &[
                    ("src/lib.rs", "mod a;\n"),
                    ("src/a/mod.rs", "mod b;\n"),
                    ("src/a/b.rs", invoke),
                ],
                "src/a/b.rs",
            ),
        ];
        for (files, invoking) in layouts {
            let mut sources: Vec<(String, String)> = files
                .iter()
                .map(|(path, text)| (path.to_string(), text.to_string()))
                .collect();
            // The crate root defines the generator before declaring `mod a;`.
            sources[0].1 = format!("{GENERATOR}{}", sources[0].1);
            let refs: Vec<(&str, &str)> = sources
                .iter()
                .map(|(path, text)| (path.as_str(), text.as_str()))
                .collect();
            let imported = visibility(&refs).imported_definitions(Path::new(invoking));
            assert!(defines_t(&imported), "{invoking}: {imported:?}");
        }
    }

    #[test]
    fn the_call_precheck_never_hides_a_call_the_parser_finds() {
        let names: BTreeSet<String> = ["t".to_string()].into();
        for call in [
            "t!(a);",
            "t !(a);",
            "t\n!(a);",
            "t /* c */ !(a);",
            "t // c\n!(a);",
            "mod m { t!(a); }",
            "fn f() { let _ = (t!(a)); }",
        ] {
            assert!(may_call_generator(call, &names), "{call}");
            assert!(first_macro_call(call, &names).is_some(), "{call}");
        }
        for other in [
            "fn t() {}",
            "let t = 1;",
            "at!(a);",
            "t_!(a);",
            "t",
            "x!(t);",
        ] {
            assert!(!may_call_generator(other, &names), "{other}");
        }
    }

    #[test]
    fn a_file_with_no_generator_call_resolves_nothing() {
        let visibility = visibility(&[
            ("tests/main.rs", &format!("{GENERATOR}mod cases;\n")),
            ("tests/cases.rs", "fn unrelated() {}\n"),
        ]);
        assert_eq!(
            visibility.imported_definitions(Path::new("tests/cases.rs")),
            ""
        );
    }

    #[test]
    fn a_chain_deeper_than_the_limit_is_refused() {
        let mut files: Vec<(String, String)> =
            vec![("src/lib.rs".to_string(), format!("{GENERATOR}mod m1;\n"))];
        for depth in 1..=MAX_DEPTH + 1 {
            let next = if depth == MAX_DEPTH + 1 {
                "t!(x);\n".to_string()
            } else {
                format!("mod m{};\n", depth + 1)
            };
            let directory = (1..depth).map(|n| format!("m{n}/")).collect::<String>();
            files.push((format!("src/{directory}m{depth}.rs"), next));
        }
        let refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        let deepest = files[files.len() - 1].0.clone();
        let imported = visibility(&refs).imported_definitions(Path::new(&deepest));
        assert_eq!(
            imported,
            "",
            "the generator is {} modules up",
            MAX_DEPTH + 1
        );
    }

    fn imported(files: &[(&str, &str)], file: &str) -> String {
        visibility(files).imported_definitions(Path::new(file))
    }

    #[test]
    fn an_unresolved_macro_use_module_could_shadow_so_nothing_is_imported() {
        let generator = |tag: &str| {
            format!("macro_rules! t {{ ($n:ident) => {{ #[test] fn $n() {{ {tag} }} }}; }}\n")
        };
        let cases = "t!(a);\n";
        let v1 = generator("1");
        for declaration in [
            "#[macro_use] #[path = \"m2.rs\"] mod m2;\n",
            "#[cfg(feature = \"x\")] #[macro_use] mod m2;\n",
            "#[macro_use] mod missing;\n",
        ] {
            let main = format!("{v1}{declaration}mod cases;\n");
            let files = [
                ("tests/main.rs", main.as_str()),
                ("tests/m2.rs", "macro_rules! t { () => {} }\n"),
                ("tests/cases.rs", cases),
            ];
            assert_eq!(imported(&files, "tests/cases.rs"), "", "{declaration}");
        }
        let inline = format!(
            "{v1}#[macro_use]\nmod inner {{ macro_rules! t {{ () => {{}} }} }}\nmod cases;\n"
        );
        let files = [
            ("tests/main.rs", inline.as_str()),
            ("tests/cases.rs", cases),
        ];
        assert_eq!(imported(&files, "tests/cases.rs"), "", "inline macro_use");
    }

    #[test]
    fn a_definition_that_cannot_be_listed_refuses_the_older_one() {
        let main = format!(
            "{GENERATOR}macro_rules! t {{ ($n:ident) => {{ #[test] fn $n() {{ \"a\nb\"; }} }}; }}\nmod cases;\n"
        );
        let files = [
            ("tests/main.rs", main.as_str()),
            ("tests/cases.rs", "t!(a);\n"),
        ];
        assert_eq!(imported(&files, "tests/cases.rs"), "");
    }

    #[test]
    fn a_macro_use_module_declared_after_the_call_is_not_in_scope() {
        let main = "t!(a);\n#[macro_use]\nmod macros;\n";
        let files = [("tests/main.rs", main), ("tests/macros.rs", GENERATOR)];
        assert_eq!(imported(&files, "tests/main.rs"), "");
        let before = "#[macro_use]\nmod macros;\nt!(a);\n";
        let files = [("tests/main.rs", before), ("tests/macros.rs", GENERATOR)];
        assert!(defines_t(&imported(&files, "tests/main.rs")));
    }

    #[test]
    fn a_path_or_cfg_declaration_of_the_module_elsewhere_makes_the_parent_ambiguous() {
        let main = format!("{GENERATOR}mod cases;\n");
        let other = "#[path = \"../tests/cases.rs\"]\nmod cases;\n";
        let files = [
            ("tests/main.rs", main.as_str()),
            ("tests/other.rs", other),
            ("tests/cases.rs", "t!(a);\n"),
        ];
        assert_eq!(imported(&files, "tests/cases.rs"), "");
    }

    #[test]
    fn a_path_value_ending_in_the_file_name_may_mount_it() {
        for source in [
            "#[path = \"tool.rs\"]\nmod mounted;\n",
            "#[path=\"../bin/tool.rs\"]\nmod mounted;\n",
            "#[path = r\"tool.rs\"]\nmod mounted;\n",
            "#[path = r#\"tool.rs\"#]\nmod mounted;\n",
            "#[path /* x */ = \"tool.rs\"]\nmod mounted;\n",
            "#[path = \"\\x74ool.rs\"]\nmod mounted;\n",
            "#[path /* x */ = \"\\x74ool.rs\"]\nmod mounted;\n",
            "#[path // x\n= \"\\x74ool.rs\"]\nmod mounted;\n",
            "#[path = \"\\u{74}o\\u{6F}l.rs\"]\nmod mounted;\n",
            "#[path = \"../bin/\\\n    tool.rs\"]\nmod mounted;\n",
            "#[path = \"\\q.rs\"]\nmod mounted;\n",
            "#[path = \"..\\\\bin\\\\tool.rs\"]\nmod mounted;\n",
            "#[path = r\"..\\bin\\tool.rs\"]\nmod mounted;\n",
            "#[path = \"../bin/Tool.RS\"]\nmod mounted;\n",
            "#[cfg_attr(test, path = \"tool.rs\")]\nmod mounted;\n",
            "#[r#path = \"tool.rs\"]\nmod mounted;\n",
            "#[cfg_attr(test, r#path = \"tool.rs\")]\nmod mounted;\n",
            "macro_rules! m { ($f:literal) => { #[path = $f] mod mounted; }; }\n",
        ] {
            assert!(may_mount_file_named(source, "tool.rs"), "{source}");
        }
        for source in [
            "const NAME: &str = \"tool.rs\";\n",
            "let path = \"tool.rs\";\n",
            "#[doc = \"tool.rs\"]\nfn f() {}\n",
            "#[path = \"tool.rs.bak\"]\nmod mounted;\n",
            "#[path = \"mytool.rs\"]\nmod mounted;\n",
            "#[serde(path = some::module)]\nstruct S;\n",
            "#[path = \"\\x6Fther.rs\"]\nmod mounted;\n",
            "#[path = \"a\\\"tool.rs\"]\nmod mounted;\n",
            "#[xr#path = \"tool.rs\"]\nmod mounted;\n",
        ] {
            assert!(!may_mount_file_named(source, "tool.rs"), "{source}");
        }
    }

    #[test]
    fn only_a_mount_that_decodes_to_the_file_name_unseats_a_binary_root() {
        let tool = ("src/bin/tool.rs", "fn main() {}\n");
        for (sibling, root) in [
            ("#[path = \"helpers/\\x78.rs\"]\nmod helper;\n", true),
            ("#[path = \"\\x6Fther_tool.rs\"]\nmod helper;\n", true),
            ("#[path = \"\\x74ool.rs\"]\nmod mounted;\n", false),
            ("#[path = \"\\u{74}ool.rs\"]\nmod mounted;\n", false),
        ] {
            let v = visibility(&[tool, ("src/bin/other.rs", sibling)]);
            let found = v.crate_root(Path::new("src/bin/tool.rs"));
            assert_eq!(found.is_some(), root, "{sibling}");
        }
    }

    #[test]
    fn a_src_tests_directory_is_a_module_directory_not_a_crate_root() {
        assert!(is_root_directory(Path::new("tests")));
        assert!(is_root_directory(Path::new("crates/x/tests")));
        assert!(!is_root_directory(Path::new("src/tests")));
        assert!(!is_root_directory(Path::new("crates/x/src/tests")));
    }

    #[test]
    fn a_generator_exactly_at_the_depth_limit_is_followed() {
        let mut files: Vec<(String, String)> =
            vec![("src/lib.rs".to_string(), format!("{GENERATOR}mod m1;\n"))];
        for depth in 1..=MAX_DEPTH {
            let next = if depth == MAX_DEPTH {
                "t!(x);\n".to_string()
            } else {
                format!("mod m{};\n", depth + 1)
            };
            let directory = (1..depth).map(|n| format!("m{n}/")).collect::<String>();
            files.push((format!("src/{directory}m{depth}.rs"), next));
        }
        let refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        let deepest = files[files.len() - 1].0.clone();
        assert!(defines_t(&imported(&refs, &deepest)));
    }

    #[test]
    fn only_a_real_call_orders_the_macro_use_modules() {
        let before = [
            "assert!(x);\n#[macro_use]\nmod macros;\nt!(a);\n",
            "fn helper() { /* t!(earlier); */ }\n#[macro_use]\nmod macros;\nt!(a);\n",
            "const S: &str = \"t!(earlier)\";\n#[macro_use]\nmod macros;\nt!(a);\n",
            "macro_rules! unused { () => { t!(earlier); } }\n#[macro_use]\nmod macros;\nt!(a);\n",
        ];
        for main in before {
            let files = [("tests/main.rs", main), ("tests/macros.rs", GENERATOR)];
            assert!(defines_t(&imported(&files, "tests/main.rs")), "{main}");
        }
    }

    #[test]
    fn a_cycle_through_the_anchor_alternatives_is_refused() {
        let a = "#[macro_use]\nmod b;\nt!(x);\n";
        let b = format!("{GENERATOR}#[macro_use]\nmod a;\n");
        let files = [("tests/a.rs", a), ("tests/b.rs", b.as_str())];
        assert_eq!(imported(&files, "tests/a.rs"), "");
    }

    /// Resolvers built over the same source allocations (the facts pass, then
    /// the classifier, or a clone) must share the derived scope instead of
    /// parsing each file again; a different allocation holding the same text
    /// is a different key and derives its own.
    #[test]
    fn resolvers_over_one_source_share_its_scope() {
        let source: Arc<str> = Arc::from("macro_rules! t { () => { #[test] fn a() {} }; }\n");
        let path = PathBuf::from("tests/a.rs");
        let build = |source: &Arc<str>| {
            MacroVisibility::new(std::iter::once((path.clone(), Arc::clone(source))))
        };
        let (first, second) = (build(&source), build(&source));
        let (a, b) = (first.scope(&path), second.scope(&path));
        assert!(a.is_some() && b.is_some(), "a clean macro file has a scope");
        let shared = a
            .as_ref()
            .zip(b.as_ref())
            .is_some_and(|(a, b)| Arc::ptr_eq(a, b));
        assert!(shared, "the second resolver re-derived the scope");
        let copy: Arc<str> = Arc::from(&*source);
        let other = build(&copy).scope(&path);
        assert!(other.is_some_and(|other| a.as_ref().is_some_and(|a| !Arc::ptr_eq(&other, a))));
    }

    #[test]
    fn a_stale_entry_at_a_reused_address_is_not_returned() {
        let source: Arc<str> = Arc::from("macro_rules! t { () => { #[test] fn a() {} }; }\n");
        let key = Arc::as_ptr(&source).cast::<u8>() as usize;
        // An entry at this address whose `Weak` points at a freed allocation,
        // as after the address was reused: it must be ignored, not returned.
        let dead: Weak<str> = Arc::downgrade(&Arc::<str>::from("fn gone() {}"));
        let bogus = Arc::new(MacroScope::default());
        lock_shared_scopes()
            .get_or_insert_with(HashMap::new)
            .insert(key, (dead, Some(Arc::clone(&bogus))));
        let derived = shared_scope(&source);
        assert!(derived.is_some_and(|scope| !Arc::ptr_eq(&scope, &bogus)));
    }
}
