//! Run-local complete-source authority. Keep immutable parser storage (green
//! nodes) shared; each consumer creates its own thread-local red syntax view.
//! Unknown parses and ambiguous declarations are cached as unknown, never sync.

use super::{
    NameScopes,
    name_scope::{
        TreeScopeIndex, every_mention_bound_locally_in_fragment,
        every_mention_bound_locally_in_tree, name_scopes_for_test_caller,
        nested_block_renames_in_tree,
    },
    parse_clean_source_file,
    ra::LineIndex,
};
use crate::analysis::facts::MacroGeneratedOrigin;
use crate::analysis::facts::cfg_predicates::attribute_build_availability;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::{
    AstNode, AstPtr, Parse, SourceFile, SyntaxKind, TextRange,
    ast::{self, HasAttrs, HasGenericParams, HasName},
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

type SnapshotSlot = (Arc<str>, Arc<OnceLock<Arc<SourceSnapshot>>>);

/// Source bytes whose file snapshots (each holding a full parse tree, which
/// is a few times its source size) the run-wide memo keeps resident. Without a
/// bound the memo pinned a tree for nearly every workspace file a probe ever
/// touched: about 310 MB of a 1.37 GB live heap on this repository's own
/// `check`. Past the bound the least recently used snapshots leave the memo;
/// a reader already holding one keeps it, and a later lookup rebuilds the
/// same snapshot from the same source. Probes visit a file's snapshot in
/// short bursts, so a small window keeps nearly all hits: on this
/// repository's `check`, 8 MiB instead of 24 MiB cut peak RSS by about
/// 130 MB (1.41 GB to 1.28 GB) with wall time and output unchanged; 2 MiB
/// saved about 55 MB more but started to cost wall time.
const FILE_SNAPSHOT_RESIDENT_SOURCE_BYTES: usize = 8 * 1024 * 1024;

/// The file-snapshot memo, least recently used first out once its resident
/// source exceeds [`FILE_SNAPSHOT_RESIDENT_SOURCE_BYTES`].
#[derive(Default)]
struct FileSnapshots {
    entries: BTreeMap<PathBuf, (SnapshotSlot, u64)>,
    clock: u64,
    resident_bytes: usize,
}

impl FileSnapshots {
    fn slot(&mut self, file: &Path, source: &Arc<str>) -> Arc<OnceLock<Arc<SourceSnapshot>>> {
        self.clock += 1;
        let clock = self.clock;
        if let Some(((known, slot), used)) = self.entries.get_mut(file) {
            // Retain the source Arc, so an allocation address cannot be reused
            // under this entry. Replacement (including test-only file edits)
            // receives a fresh slot even when path/coordinates are unchanged.
            if Arc::ptr_eq(known, source) {
                *used = clock;
                return Arc::clone(slot);
            }
            self.resident_bytes = self.resident_bytes.saturating_sub(known.len());
            self.entries.remove(file);
        }
        let slot: Arc<OnceLock<Arc<SourceSnapshot>>> = Arc::default();
        self.resident_bytes += source.len();
        self.entries.insert(
            file.to_path_buf(),
            ((Arc::clone(source), Arc::clone(&slot)), clock),
        );
        self.evict_past_budget(file);
        slot
    }

    /// Drop least recently used entries (never `keep`) until the resident
    /// source fits the budget.
    fn evict_past_budget(&mut self, keep: &Path) {
        while self.resident_bytes > FILE_SNAPSHOT_RESIDENT_SOURCE_BYTES {
            let Some(oldest) = self
                .entries
                .iter()
                .filter(|(path, _)| path.as_path() != keep)
                .min_by_key(|(_, (_, used))| *used)
                .map(|(path, _)| path.clone())
            else {
                return;
            };
            if let Some(((source, _), _)) = self.entries.remove(&oldest) {
                self.resident_bytes = self.resident_bytes.saturating_sub(source.len());
            }
        }
    }
}
// The containing snapshot supplies exact file/source identity; retain symbol,
// name and both coordinates so equal names/lines never alias query answers.
type FunctionKey = (String, String, usize, usize);
type CallerKey = (String, usize, usize, Option<MacroGeneratedOrigin>);
// The snapshot fixes source/file identity; retain every remaining shadow input.
type ShadowKey = (
    String,
    usize,
    usize,
    String,
    bool,
    Option<(PathBuf, String, usize)>,
);

/// What a parent file's root says about one receiver name, before the
/// per-owner exemptions: the part of the parent-chain shadow check that
/// depends only on the file and the name (#10809).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RootShadow {
    /// The root neither declares nor renames the name: no shadow.
    NotShadowing,
    /// The name is declared but the file does not parse cleanly: refuse.
    Unparseable,
    /// A root item declares or renames the name; the owner exemptions decide.
    Declared,
}

pub(crate) struct FunctionScope {
    pub(crate) name: String,
    pub(crate) start_line: usize,
    pub(crate) end_line: usize,
    pub(crate) modules: Vec<TextRange>,
}

pub(crate) struct ModuleScope {
    pub(crate) item: AstPtr<ast::Module>,
    pub(crate) range: TextRange,
    pub(crate) start_line: usize,
    pub(crate) end_line: usize,
}

/// Immutable byte ancestry and inclusive lines, including same-line siblings.
/// Red AST nodes are reconstructed by each reader from the shared green parse.
pub(crate) struct SourceScopes {
    pub(crate) functions: Vec<FunctionScope>,
    pub(crate) modules: Vec<ModuleScope>,
}

/// The fragment memo trades memory for CPU only for small, repeated fragments
/// (assertion operands, synthetic helper bodies). Larger texts and entries past
/// the cap are parsed transiently, so a repo-scale scan cannot grow the memo
/// with every distinct test body.
const FRAGMENT_MEMO_MAX_TEXT_BYTES: usize = 2048;
const FRAGMENT_MEMO_MAX_ENTRIES: usize = 4096;

#[derive(Default)]
pub(crate) struct SourceSyntaxMemos {
    files: Mutex<FileSnapshots>,
    // Syntax only: content-identical fragments may share immutable green nodes.
    // Call-site scope, offsets and owner-dependent answers are never cached here.
    fragments: Mutex<BTreeMap<String, Option<Parse<SourceFile>>>>,
}

impl Clone for SourceSyntaxMemos {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for SourceSyntaxMemos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceSyntaxMemos").finish_non_exhaustive()
    }
}

impl SourceSyntaxMemos {
    pub(crate) fn parse_fragment(&self, text: &str) -> Option<Parse<SourceFile>> {
        // Large texts are parsed transiently and the memo stops growing at its
        // entry cap, so a repo-scale scan cannot accumulate every distinct body.
        if text.len() > FRAGMENT_MEMO_MAX_TEXT_BYTES {
            return parse_clean_source_file(text);
        }
        // Parse outside the index-wide lock; the first stored entry wins so
        // concurrent callers converge on one shared green tree.
        if let Ok(fragments) = self.fragments.lock()
            && let Some(parse) = fragments.get(text)
        {
            return parse.clone();
        }
        let parse = parse_clean_source_file(text);
        match self.fragments.lock() {
            Ok(mut fragments) => {
                if let Some(existing) = fragments.get(text) {
                    return existing.clone();
                }
                if fragments.len() < FRAGMENT_MEMO_MAX_ENTRIES {
                    fragments.insert(text.to_string(), parse.clone());
                }
                parse
            }
            Err(_) => parse,
        }
    }

    /// How many short texts have been parsed and kept.
    #[cfg(test)]
    pub(crate) fn fragment_count(&self) -> usize {
        self.fragments.lock().map_or(0, |fragments| fragments.len())
    }

    pub(crate) fn get(&self, index: &RustIndex, file: &Path) -> Option<Arc<SourceSnapshot>> {
        let facts = index.files().get(file)?;
        let source = &facts.data().source;
        let slot = self
            .files
            .lock()
            .ok()
            .map(|mut files| files.slot(file, source));
        Some(match slot {
            Some(slot) => Arc::clone(slot.get_or_init(|| Arc::new(SourceSnapshot::new(source)))),
            None => Arc::new(SourceSnapshot::new(source)),
        })
    }
}

/// Where one file can bind a name as a local value through a pattern
/// (#15801): a closure or function parameter, a `for`, `match`, `if let` or
/// `while let` binding, or any `let` pattern.
pub(crate) struct PatternBinders {
    /// The unraw name of every identifier pattern in the parsed tree. An
    /// identifier pattern is the only syntax that binds a local value, so
    /// this set is exact for parsed code.
    pub(crate) names: std::collections::BTreeSet<String>,
    /// Byte ranges of the outermost macro argument groups, in source order.
    /// The parser keeps macro arguments as tokens, so a binder written
    /// inside one is not in `names` and needs a textual reading.
    pub(crate) macro_ranges: Vec<std::ops::Range<usize>>,
}

impl PatternBinders {
    fn read(tree: &SourceFile) -> Self {
        let mut names = std::collections::BTreeSet::new();
        let mut macro_ranges = Vec::new();
        for node in tree.syntax().descendants() {
            if let Some(pattern) = ast::IdentPat::cast(node.clone()) {
                if let Some(name) = pattern.name() {
                    names.insert(name.text().trim_start_matches("r#").to_string());
                }
            } else if node.kind() == SyntaxKind::TOKEN_TREE
                && node
                    .parent()
                    .is_some_and(|parent| parent.kind() != SyntaxKind::TOKEN_TREE)
                && !node
                    .ancestors()
                    .any(|ancestor| ancestor.kind() == SyntaxKind::ATTR)
            {
                let range = node.text_range();
                macro_ranges.push(usize::from(range.start())..usize::from(range.end()));
            }
        }
        Self {
            names,
            macro_ranges,
        }
    }
}

pub(crate) struct SourceSnapshot {
    parse: Option<Parse<SourceFile>>,
    lines: LineIndex,
    declarations: Mutex<BTreeMap<FunctionKey, Option<bool>>>,
    scopes: Mutex<BTreeMap<CallerKey, Option<Arc<NameScopes>>>>,
    scope_index: OnceLock<TreeScopeIndex>,
    nesting: Mutex<BTreeMap<(String, usize, bool), Option<ItemNesting>>>,
    lexical_items: OnceLock<Option<SourceScopes>>,
    shadows: Mutex<BTreeMap<ShadowKey, bool>>,
    root_shadows: Mutex<BTreeMap<(String, bool), RootShadow>>,
    masked: OnceLock<String>,
    root_impl_lines: OnceLock<Vec<(usize, usize)>>,
    pattern_binders: OnceLock<Option<PatternBinders>>,
    local_macro_calls: OnceLock<Vec<super::LocalMacroCall>>,
    #[cfg(test)]
    shadow_computations: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    root_shadow_computations: std::sync::atomic::AtomicUsize,
}

impl SourceSnapshot {
    pub(crate) fn tree(&self) -> Option<SourceFile> {
        self.parse.as_ref().map(Parse::tree)
    }

    /// The scope-resolved calls in this file. Several findings may name
    /// different no-assertion rows from the same test file.
    pub(crate) fn local_macro_calls(&self) -> &[super::LocalMacroCall] {
        self.local_macro_calls.get_or_init(|| {
            self.tree().map_or_else(Vec::new, |tree| {
                super::local_assertion_macros::local_macro_calls_in(&tree, &self.lines)
            })
        })
    }

    /// The 1-based line of `offset` in this snapshot's source.
    pub(crate) fn line(&self, offset: ra_ap_syntax::TextSize) -> usize {
        self.lines.line(offset)
    }

    pub(crate) fn new(source: &str) -> Self {
        Self {
            parse: parse_clean_source_file(source),
            lines: LineIndex::new(source),
            declarations: Mutex::default(),
            scopes: Mutex::default(),
            scope_index: OnceLock::new(),
            nesting: Mutex::default(),
            lexical_items: OnceLock::new(),
            shadows: Mutex::default(),
            root_shadows: Mutex::default(),
            masked: OnceLock::new(),
            root_impl_lines: OnceLock::new(),
            pattern_binders: OnceLock::new(),
            local_macro_calls: OnceLock::new(),
            #[cfg(test)]
            shadow_computations: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            root_shadow_computations: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Inclusive 1-based line ranges of the `impl` blocks that are direct items
    /// of the file root, in source order, built once per snapshot. Lines count
    /// the parsed tree's own text, so the answer is identical to counting
    /// newlines before each range edge; a per-probe rebuild copied the whole
    /// file text and rescanned it for every `impl`.
    pub(crate) fn root_impl_lines(&self) -> &[(usize, usize)] {
        self.root_impl_lines.get_or_init(|| {
            let Some(tree) = self.tree() else {
                return Vec::new();
            };
            let syntax = tree.syntax();
            let lines = LineIndex::new(&syntax.text().to_string());
            syntax
                .children()
                .filter_map(ast::Impl::cast)
                .map(|item| {
                    let range = item.syntax().text_range();
                    (lines.line(range.start()), lines.line(range.end()))
                })
                .collect()
        })
    }

    pub(crate) fn lexical_items(&self) -> Option<&SourceScopes> {
        self.lexical_items
            .get_or_init(|| {
                let tree = self.tree()?;
                Some(SourceScopes {
                    functions: tree
                        .syntax()
                        .descendants()
                        .filter_map(ast::Fn::cast)
                        .filter_map(|f| {
                            let name = f.name()?.text().to_string();
                            let range = f.syntax().text_range();
                            Some(FunctionScope {
                                name: name.strip_prefix("r#").unwrap_or(&name).to_string(),
                                start_line: self.lines.line(range.start()),
                                end_line: self.lines.line(range.end()),
                                modules: f
                                    .syntax()
                                    .ancestors()
                                    .filter_map(ast::Module::cast)
                                    .map(|m| m.syntax().text_range())
                                    .collect(),
                            })
                        })
                        .collect(),
                    modules: tree
                        .syntax()
                        .descendants()
                        .filter_map(ast::Module::cast)
                        .map(|m| {
                            let range = m.syntax().text_range();
                            ModuleScope {
                                item: AstPtr::new(&m),
                                range,
                                start_line: self.lines.line(range.start()),
                                end_line: self.lines.line(range.end()),
                            }
                        })
                        .collect(),
                })
            })
            .as_ref()
    }

    pub(crate) fn shadow_answer(&self, key: ShadowKey, compute: impl FnOnce() -> bool) -> bool {
        let compute = || {
            #[cfg(test)]
            self.shadow_computations
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            compute()
        };
        // Compute outside the lock: a miss parses and scans the file, and a
        // guard held across that stalled every other worker that needed any
        // key of this snapshot. The answer is pure in the snapshot and the
        // key, so workers that miss together agree and the first insert wins.
        if let Ok(memo) = self.shadows.lock()
            && let Some(found) = memo.get(&key)
        {
            return *found;
        }
        let answer = compute();
        match self.shadows.lock() {
            Ok(mut memo) => *memo.entry(key).or_insert(answer),
            Err(_) => answer,
        }
    }

    /// The file's pattern binders, read once per snapshot, or `None` when the
    /// file has no clean parse.
    pub(crate) fn pattern_binders(&self) -> Option<&PatternBinders> {
        self.pattern_binders
            .get_or_init(|| self.tree().map(|tree| PatternBinders::read(&tree)))
            .as_ref()
    }

    /// The file's comment-and-string-masked source, built once per snapshot.
    pub(crate) fn masked_source(&self, mask: impl FnOnce() -> String) -> &str {
        self.masked.get_or_init(mask)
    }

    /// The owner-independent answer for one name, computed outside the lock
    /// so a slow parse never stalls a reader of another name. The answer is
    /// pure in the snapshot's source and the key, so two workers that miss
    /// together agree and the first insert wins; the memo bounds repeated
    /// work to the workers that race on one first miss, not to exactly one.
    pub(crate) fn root_shadow(
        &self,
        base: &str,
        trait_kind: bool,
        compute: impl FnOnce() -> RootShadow,
    ) -> RootShadow {
        let key = (base.to_string(), trait_kind);
        if let Ok(memo) = self.root_shadows.lock()
            && let Some(found) = memo.get(&key)
        {
            return *found;
        }
        let answer = compute();
        #[cfg(test)]
        self.root_shadow_computations
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        match self.root_shadows.lock() {
            Ok(mut memo) => *memo.entry(key).or_insert(answer),
            Err(_) => answer,
        }
    }

    #[cfg(test)]
    pub(crate) fn root_shadow_computations(&self) -> usize {
        self.root_shadow_computations
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn shadow_computations(&self) -> usize {
        self.shadow_computations
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn declaration_is_async(&self, function: &FunctionSummary) -> Option<bool> {
        let key = (
            function.id.0.clone(),
            function.name.clone(),
            function.start_line,
            function.end_line,
        );
        let compute = || Some(self.declaration(function)?.async_token().is_some());
        match self.declarations.lock() {
            Ok(mut memo) => *memo.entry(key).or_insert_with(compute),
            Err(_) => compute(),
        }
    }

    /// The paths nested blocks of the authored test `caller` rename to
    /// `name` when every bare mention of `name` in its body sits in such a
    /// block (#14069); see `nested_block_renames_in_tree`. `None` for a
    /// macro-generated test, whose body the file does not spell.
    /// `ancestors` are the enclosing module files, nearest first, up to the
    /// crate root; `None` when that chain is not known.
    pub(crate) fn nested_block_renames(
        &self,
        caller: &TestSummary,
        ancestors: Option<&[SourceFile]>,
        name: &str,
    ) -> Option<Vec<Vec<String>>> {
        if caller.generated.is_some() {
            return None;
        }
        let tree = self.parse.as_ref()?.tree();
        nested_block_renames_in_tree(
            &tree,
            ancestors,
            &self.lines,
            caller.start_line,
            &caller.name,
            name,
        )
    }

    /// Whether every mention of `name` in the test `caller` is bound by a
    /// local of its body (#14552); see `every_mention_bound_locally_in_tree`.
    /// A macro-generated test, whose body the file does not spell, is read
    /// from `generated_body`, its parsed expansion; without one it answers
    /// `false`, as does an unparsed file.
    pub(crate) fn every_mention_bound_locally(
        &self,
        caller: &TestSummary,
        ancestors: Option<&[SourceFile]>,
        generated_body: Option<&SourceFile>,
        name: &str,
    ) -> bool {
        let Some(parse) = self.parse.as_ref() else {
            return false;
        };
        if caller.generated.is_some() {
            return generated_body.is_some_and(|fragment| {
                every_mention_bound_locally_in_fragment(&parse.tree(), ancestors, fragment, name)
            });
        }
        every_mention_bound_locally_in_tree(
            &parse.tree(),
            ancestors,
            &self.lines,
            caller.start_line,
            &caller.name,
            name,
        )
    }

    /// Recover the unique full-source declaration, including qualifiers,
    /// attributes and lexical ancestry omitted from indexed body slices.
    pub(crate) fn declaration(&self, function: &FunctionSummary) -> Option<ast::Fn> {
        let tree = self.parse.as_ref()?.tree();
        let mut matches = tree
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|item| {
                item.name()
                    .is_some_and(|name| name.text() == function.name.as_str())
                    && item.fn_token().is_some_and(|token| {
                        (self.lines.line(item.syntax().text_range().start())
                            ..=self.lines.line(token.text_range().start()))
                            .contains(&function.start_line)
                    })
            });
        match (matches.next(), matches.next()) {
            (Some(item), None) => Some(item),
            _ => None,
        }
    }

    /// Whether `function` is a directly callable inherent associated fn of
    /// `ty`: its parent is the item list of an inherent `impl` that sits at
    /// module level (not inside a block or const), neither it nor its impl or
    /// enclosing modules carries a `cfg` other than `cfg(test)`, or a `cfg_attr`
    /// that may introduce one (availability is unestablished; a `cfg_attr`
    /// introducing only ordinary attributes removes nothing), and no generic
    /// parameter of the fn or the impl is spelled
    /// `ty` (that name would then be a type variable, not the owner). `None`
    /// when the declaration is ambiguous or the file does not parse.
    pub(crate) fn inherent_factory_declaration_is_authoritative(
        &self,
        function: &FunctionSummary,
        ty: &str,
    ) -> Option<bool> {
        let item = self.declaration(function)?;
        // `r#Widget` and `Widget` are one identifier; compare their canonical form.
        let unraw = |text: &str| text.strip_prefix("r#").unwrap_or(text).to_string();
        let ty = unraw(ty);
        let spelled = |list: Option<ast::GenericParamList>| {
            list.into_iter()
                .flat_map(|list| list.generic_params())
                .any(|param| match param {
                    ast::GenericParam::TypeParam(param) => {
                        param.name().is_some_and(|name| unraw(name.text()) == ty)
                    }
                    ast::GenericParam::ConstParam(param) => {
                        param.name().is_some_and(|name| unraw(name.text()) == ty)
                    }
                    ast::GenericParam::LifetimeParam(_) => false,
                })
        };
        let unestablished_cfg = |node: &dyn HasAttrs| {
            node.attrs().any(|attr| {
                // Token text without trivia, so a comment between `cfg` and `(`
                // cannot hide the predicate; raw identifiers are canonicalized.
                let text: String = attr
                    .syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .filter(|token| !token.kind().is_trivia())
                    .map(|token| unraw(token.text()))
                    .collect();
                if text.starts_with("#[cfg_attr(") {
                    // `cfg_attr` never removes the item by itself: only a
                    // `cfg` it introduces can. The cfg authority answers
                    // whether the item stays in both the test build and the
                    // plain build that integration tests link (#17827).
                    // Anything it cannot read stays unestablished.
                    let source = attr.syntax().text().to_string();
                    return [true, false]
                        .into_iter()
                        .any(|test| attribute_build_availability(&source, test) != Some(true));
                }
                text.starts_with("#[cfg(") && text != "#[cfg(test)]"
            })
        };
        let Some(list) = item.syntax().parent().and_then(ast::AssocItemList::cast) else {
            return Some(false);
        };
        let Some(imp) = list.syntax().parent().and_then(ast::Impl::cast) else {
            return Some(false);
        };
        if imp.trait_().is_some()
            || spelled(item.generic_param_list())
            || spelled(imp.generic_param_list())
        {
            return Some(false);
        }
        if unestablished_cfg(&item) || unestablished_cfg(&imp) {
            return Some(false);
        }
        for ancestor in imp.syntax().ancestors().skip(1) {
            if let Some(module) = ast::Module::cast(ancestor.clone()) {
                if unestablished_cfg(&module) {
                    return Some(false);
                }
            } else if !(ast::ItemList::can_cast(ancestor.kind())
                || ast::SourceFile::can_cast(ancestor.kind()))
            {
                return Some(false);
            }
        }
        Some(true)
    }

    /// RIPR-SPEC-0197 early-return literal guards: whether `function` is a plain
    /// module-level free `fn` whose body the declaration cannot rewrite or
    /// reinterpret. It carries no `async`/`const`/`unsafe`/`default`/ABI
    /// qualifier, generic parameter, `where` clause or `self` receiver and no
    /// attribute beyond `#[inline]`, `#[inline(always)]` and `#[must_use]`;
    /// it sits directly in a source file or an inline module (not a block,
    /// `impl`, `trait` or macro), and no enclosing module carries a `cfg`
    /// other than `cfg(test)` or any `cfg_attr`. `None` when the declaration is
    /// ambiguous or the file does not parse.
    pub(crate) fn plain_free_fn_declaration(&self, function: &FunctionSummary) -> Option<bool> {
        let item = self.declaration(function)?;
        let attribute_text = |attr: &ast::Attr| -> String {
            attr.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .map(|token| token.text().to_string())
                .collect()
        };
        if item.async_token().is_some()
            || item.const_token().is_some()
            || item.unsafe_token().is_some()
            || item.default_token().is_some()
            || item.abi().is_some()
            || item.generic_param_list().is_some()
            || item.where_clause().is_some()
            || item
                .param_list()
                .is_none_or(|list| list.self_param().is_some())
            || item.attrs().any(|attr| {
                !matches!(
                    attribute_text(&attr).as_str(),
                    "#[inline]" | "#[inline(always)]" | "#[must_use]"
                )
            })
        {
            return Some(false);
        }
        for ancestor in item.syntax().ancestors().skip(1) {
            if let Some(module) = ast::Module::cast(ancestor.clone()) {
                if module.attrs().any(|attr| {
                    let text = attribute_text(&attr);
                    text.starts_with("#[cfg_attr(")
                        || (text.starts_with("#[cfg(") && text != "#[cfg(test)]")
                }) {
                    return Some(false);
                }
            } else if !(ast::ItemList::can_cast(ancestor.kind())
                || ast::SourceFile::can_cast(ancestor.kind()))
            {
                return Some(false);
            }
        }
        Some(true)
    }

    pub(crate) fn name_scopes(&self, caller: &TestSummary) -> Option<Arc<NameScopes>> {
        let key = (
            caller.name.clone(),
            caller.start_line,
            caller.end_line,
            caller.generated,
        );
        let compute = || {
            let tree = self.parse.as_ref()?.tree();
            // One index per file: every test of the file reads the file's
            // functions and module scopes from it (#15185).
            let index = self
                .scope_index
                .get_or_init(|| TreeScopeIndex::new(&tree, &self.lines));
            name_scopes_for_test_caller(
                &tree,
                &self.lines,
                Some(index),
                caller.start_line,
                &caller.name,
                caller.generated,
            )
            .map(Arc::new)
        };
        match self.scopes.lock() {
            Ok(mut memo) => memo.entry(key).or_insert_with(compute).clone(),
            Err(_) => compute(),
        }
    }
}

/// Where a `fn` sits among its file's inline modules (#6974).
#[derive(Clone, Debug)]
pub(crate) struct ItemNesting {
    /// The inline modules enclosing the `fn`, outermost first.
    pub(crate) modules: Vec<String>,
    /// Whether the `fn` or an enclosing inline module carries a `cfg` or
    /// `cfg_attr` attribute. A complementary cfg may then compile a
    /// same-named `static`, `const`, `use` or module in its place, so a path
    /// to the module no longer has to reach the `fn` (#7061 review).
    pub(crate) cfg_gated: bool,
}

impl SourceSnapshot {
    pub(crate) fn item_nesting(
        &self,
        name: &str,
        line: usize,
        allow_impl: bool,
    ) -> Option<ItemNesting> {
        let key = (name.to_string(), line, allow_impl);
        match self.nesting.lock() {
            Ok(mut memo) => memo
                .entry(key)
                .or_insert_with(|| self.compute_item_nesting(name, line, allow_impl))
                .clone(),
            Err(_) => self.compute_item_nesting(name, line, allow_impl),
        }
    }

    fn compute_item_nesting(
        &self,
        name: &str,
        line: usize,
        allow_impl: bool,
    ) -> Option<ItemNesting> {
        let base = |text: String| {
            if let Some(stripped) = text.strip_prefix("r#") {
                stripped.to_string()
            } else {
                text
            }
        };
        let wanted = name.strip_prefix("r#").unwrap_or(name);
        let mut found = self
            .parse
            .as_ref()?
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                function
                    .name()
                    .is_some_and(|ident| base(ident.text().to_string()) == wanted)
                    && {
                        let range = function.syntax().text_range();
                        let start = self.lines.line(range.start());
                        let end = self.lines.line(range.end());
                        start <= line && line <= end
                    }
            });
        let Some(function) = found.next() else {
            return self.generated_item_nesting(wanted, line);
        };
        if found.next().is_some() {
            return None;
        }
        let mut modules = Vec::new();
        // An inner `#![cfg]` in the body gates the whole fn too.
        let mut cfg_gated = has_cfg_attr(&function)
            || function
                .body()
                .and_then(|body| body.stmt_list())
                .is_some_and(|statements| has_cfg_attr(&statements));
        for ancestor in function.syntax().ancestors().skip(1) {
            if let Some(module) = ast::Module::cast(ancestor.clone()) {
                cfg_gated |= has_cfg_attr(&module)
                    || module.item_list().is_some_and(|items| has_cfg_attr(&items));
                modules.push(base(module.name()?.text().to_string()));
            } else if allow_impl && let Some(implementation) = ast::Impl::cast(ancestor.clone()) {
                cfg_gated |= has_cfg_attr(&implementation);
            } else if !(ast::ItemList::can_cast(ancestor.kind())
                || ast::SourceFile::can_cast(ancestor.kind())
                || allow_impl && ast::AssocItemList::can_cast(ancestor.kind()))
            {
                return None;
            }
        }
        modules.reverse();
        Some(ItemNesting { modules, cfg_gated })
    }

    /// RIPR-SPEC-0197 generated owners (#9478): a function no `fn` item
    /// spells, generated by the item-position owner-macro invocation on
    /// `line` (`syntax::generated_owner_macros`), is nested where that
    /// invocation is. The expansion already refused any attribute on the
    /// invocation, its definition or an enclosing item, so a cfg found here
    /// still gates it.
    fn generated_item_nesting(&self, name: &str, line: usize) -> Option<ItemNesting> {
        let root = self.parse.as_ref()?.tree();
        let source = root.syntax().text().to_string();
        let expansion = super::expand_owner_macro_at(&source, line)?;
        if expansion.owner_name != name {
            return None;
        }
        let base = |text: String| {
            if let Some(stripped) = text.strip_prefix("r#") {
                stripped.to_string()
            } else {
                text
            }
        };
        let call = root
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .find(|call| {
                self.lines.line(call.syntax().text_range().start()) == line
                    && call.syntax().parent().is_some_and(|parent| {
                        ast::SourceFile::can_cast(parent.kind())
                            || ast::ItemList::can_cast(parent.kind())
                    })
            })?;
        let mut modules = Vec::new();
        let mut cfg_gated = has_cfg_attr(&call);
        for ancestor in call.syntax().ancestors().skip(1) {
            if let Some(module) = ast::Module::cast(ancestor.clone()) {
                cfg_gated |= has_cfg_attr(&module)
                    || module.item_list().is_some_and(|items| has_cfg_attr(&items));
                modules.push(base(module.name()?.text().to_string()));
            } else if !(ast::ItemList::can_cast(ancestor.kind())
                || ast::SourceFile::can_cast(ancestor.kind()))
            {
                return None;
            }
        }
        modules.reverse();
        Some(ItemNesting { modules, cfg_gated })
    }
}

/// Whether `node` carries a `cfg` or `cfg_attr` attribute, outer or inner.
pub(crate) fn has_cfg_attr(node: &impl ast::HasAttrs) -> bool {
    // `cfg` and `cfg_attr` parse to their own metas, which have no `path`.
    // #21514: the raw spellings `r#cfg` and `r#cfg_attr` are the same
    // attributes and parse as plain path metas.
    node.attrs().any(|attr| {
        matches!(
            attr.meta(),
            Some(ast::Meta::CfgMeta(_) | ast::Meta::CfgAttrMeta(_))
        ) || attr
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| name.text() == "r#cfg" || name.text() == "r#cfg_attr")
    })
}

#[cfg(test)]
mod tests;
