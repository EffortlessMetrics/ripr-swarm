use crate::domain::{OracleKind, OracleStrength, SymbolId};
#[cfg(test)]
use ra_ap_syntax::Edition;
use ra_ap_syntax::{
    AstNode, SourceFile, SyntaxKind, SyntaxNode, TextRange as SourceRange, TextSize,
    ast::{self, HasAttrs, HasGenericArgs, HasGenericParams, HasModuleItem, HasName},
};
mod awaited_helper;
mod closure_callbacks;
#[cfg(test)]
mod module_scope_walk_tests;
mod owner_scopes;
mod probe_shapes;
mod property_macros;
pub(crate) use awaited_helper::{
    awaited_wherever_named, every_mention_awaited, helper_defers_code,
};
pub(crate) use closure_callbacks::{
    ForwardedCallbackParam, InvokedCallbackParam, LendableNames, ModuleStaticsByFn,
    call_making_closure_positions, closure_argument_positions, closure_argument_positions_many,
    forwarded_callback_params, invoked_callback_params, invoked_callback_params_many,
    lendable_names, macro_call_columns, module_statics_by_fn, opaque_callable_param_names,
    param_never_mentioned, passes_call_making_closure, passes_call_making_closure_many,
    unconditionally_invoked_param_positions,
};
pub(crate) use owner_scopes::{EnclosingScopeKind, enclosing_scopes};
use probe_shapes::extract_parser_probe_shapes;
#[cfg(test)]
mod probe_shape_walk_tests;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use super::module_tree::{block_inline_modules, enclosing_inline_modules};

use super::super::extract::ShadowAuthority;
use super::super::extract::arrow_row_oracles_for_fn;
use super::super::extract::extract_pattern_words;
use super::super::extract::retain_reached_oracles;
use super::super::facts::FileFacts;
use super::super::facts::FunctionContainer;
use super::super::facts::FunctionImplContext;
use super::super::facts::FunctionItemFact;
use super::super::facts::FunctionSourceRole;
use super::super::facts::ModuleDeclarationFact;
use super::super::facts::ModulePathTarget;
use super::super::facts::SourceRoleProvenance;
use super::super::facts::cfg_predicates;
use super::super::facts::{BindingScopeEnd, LetBindingFact};
use super::{
    NameScope, RaRustSyntaxAdapter, RustSyntaxAdapter, SyntaxNodeFact, TextRange, UseBinding,
    name_scope::path_segments, name_scope_for_items, parse_clean_source_file, rust_nesting_refusal,
};
use crate::analysis::body_memo::BodyMemo;
use crate::analysis::facts::probe_shape_position;
use crate::analysis::rust_index::{
    FunctionFact, LazyDecls, OracleFact, ProbeShapeFact, ProbeShapeKind, SharedFactSlice,
    SourceText, TestFact, call_result_variables, classify_assertion_with, err_return_guard_oracles,
    extract_call_facts, extract_identifier_tokens, extract_line_scanned_oracles,
    extract_literal_facts, extract_return_facts, guarded_result_match_scan_with_shadow_authority,
    is_bound_result_error_assertion, is_inline_unwrap_err_error_assertion,
    is_unwrap_err_bound_error_assertion, unwrap_err_bound_variables, without_unfilled_expected,
    without_unfilled_expected_parts,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RustIncludeDirective {
    pub(crate) line: usize,
    pub(crate) expression: String,
    pub(crate) literal_path: Option<PathBuf>,
    pub(crate) is_file_level: bool,
    /// True when the `include!` invocation's own attributes structurally
    /// require a test build (`#[cfg(test)] include!(...)`) — the invocation
    /// then only exists in test builds (#3533).
    pub(crate) requires_test: bool,
}

/// Extract actual `include!` macro nodes from parser-backed Rust syntax.
/// Comments, string contents, and similarly named macros never enter this
/// producer. Non-literal token trees remain explicit unsupported directives.
pub(crate) fn rust_include_directives(
    _path: &Path,
    text: &str,
    max_directives: usize,
) -> Result<Vec<RustIncludeDirective>, String> {
    let Some(parse) = parse_clean_source_file(text) else {
        return Err("rust_include_parent_parse_unavailable".to_string());
    };
    let line_index = LineIndex::new(text);
    let mut directives = Vec::new();
    for macro_call in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
    {
        // The macro-call node spans its attributes too, so the call's own
        // text starts at its path token: an attributed invocation
        // (`#[cfg(test)] include!(...)`) would otherwise carry the attribute
        // prefix into the callee check and be silently dropped.
        let call_range = macro_call.syntax().text_range();
        let call_start = macro_call
            .path()
            .map(|path| path.syntax().text_range().start())
            .unwrap_or(call_range.start());
        let Some(path) = macro_call.path() else {
            continue;
        };
        if !include_macro_callee_is_include(&path) {
            continue;
        }
        let expression = slice_text(text, call_start, call_range.end());
        let attributes = macro_call
            .attrs()
            .map(|attr| attr.syntax().text().to_string())
            .collect::<Vec<_>>();
        directives.push(RustIncludeDirective {
            line: line_index.line(call_start),
            literal_path: include_literal_path_from_macro_call(&macro_call),
            is_file_level: !macro_call
                .syntax()
                .ancestors()
                .skip(1)
                .any(|node| ast::Module::can_cast(node.kind())),
            requires_test: cfg_predicates::attributes_require_test(
                attributes.iter().map(String::as_str),
            ),
            expression,
        });
        if directives.len() > max_directives {
            break;
        }
    }
    directives.sort_by(|left, right| {
        left.line
            .cmp(&right.line)
            .then(left.expression.cmp(&right.expression))
    });
    Ok(directives)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RustEmbedResourceMacro {
    IncludeStr,
    IncludeBytes,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RustEmbedResourceDirective {
    pub(crate) line: usize,
    pub(crate) expression: String,
    pub(crate) literal_path: Option<PathBuf>,
    pub(crate) macro_kind: RustEmbedResourceMacro,
    /// The call is spelled without a path (`include_str!`, not
    /// `std::include_str!`), so a visible definition or import can shadow it.
    unqualified: bool,
    /// An unqualified spelling that a visible `macro_rules!`, macro 2.0
    /// definition or `use` import may shadow; it is not the std embed macro.
    /// Set by [`EmbedFileScan::directives`] for the scope it is asked about.
    pub(crate) shadowed: bool,
}

/// Which std embed macros some definition or import in a scope may shadow.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct EmbedMacroShadows {
    include_str: bool,
    include_bytes: bool,
}

impl EmbedMacroShadows {
    pub(crate) fn merge(&mut self, other: Self) {
        self.include_str |= other.include_str;
        self.include_bytes |= other.include_bytes;
    }

    fn shadows(self, kind: RustEmbedResourceMacro) -> bool {
        match kind {
            RustEmbedResourceMacro::IncludeStr => self.include_str,
            RustEmbedResourceMacro::IncludeBytes => self.include_bytes,
        }
    }

    fn mark(&mut self, name: &str) {
        match name {
            "include_str" => self.include_str = true,
            "include_bytes" => self.include_bytes = true,
            _ => {}
        }
    }
}

/// One parse of a file's embed-macro facts: the shadowing definitions and
/// imports it contains, and the `include_str!` / `include_bytes!` calls it
/// makes. The package pass and the directive pass both read this, so a file
/// is parsed once however many scopes ask about it (#13570).
#[derive(Clone, Debug)]
pub(crate) struct EmbedFileScan {
    shadows: EmbedMacroShadows,
    directives: Result<Vec<RustEmbedResourceDirective>, String>,
}

impl EmbedFileScan {
    /// Shadows this file defines or imports: `macro_rules!`, `macro` (2.0)
    /// items and `use` imports or renames that bind the name (std/core/alloc
    /// re-imports bind the same macro and are ignored). A file that does not
    /// parse fails closed: a name it mentions at all counts as shadowed.
    pub(crate) fn shadows(&self) -> EmbedMacroShadows {
        self.shadows
    }

    /// The file's embed calls with `shadowed` resolved against this file's own
    /// shadows joined with `scope_shadows` (the rest of its package). A
    /// path-qualified call (`std::include_str!`) is never shadowed.
    pub(crate) fn directives(
        &self,
        scope_shadows: EmbedMacroShadows,
    ) -> Result<Vec<RustEmbedResourceDirective>, String> {
        let mut shadows = self.shadows;
        shadows.merge(scope_shadows);
        let mut directives = self.directives.clone()?;
        for directive in &mut directives {
            directive.shadowed = directive.unqualified && shadows.shadows(directive.macro_kind);
        }
        Ok(directives)
    }
}

/// Parse `text` once and extract its embed-macro shadows and
/// `include_str!` / `include_bytes!` calls. Comments and string contents
/// never produce directives.
pub(crate) fn rust_embed_file_scan(text: &str, max_directives: usize) -> EmbedFileScan {
    let mut shadows = EmbedMacroShadows::default();
    let Some(parse) = parse_clean_source_file(text) else {
        for name in ["include_str", "include_bytes"] {
            if text.contains(name) {
                shadows.mark(name);
            }
        }
        return EmbedFileScan {
            shadows,
            directives: Err("rust_embed_resource_parent_parse_unavailable".to_string()),
        };
    };
    let line_index = LineIndex::new(text);
    let mut directives = Vec::new();
    for node in parse.tree().syntax().descendants() {
        if let Some(definition) = ast::MacroRules::cast(node.clone()) {
            if let Some(name) = definition.name() {
                shadows.mark(name.text().trim_start_matches("r#"));
            }
        } else if let Some(definition) = ast::MacroDef::cast(node.clone()) {
            if let Some(name) = definition.name() {
                shadows.mark(name.text().trim_start_matches("r#"));
            }
        } else if let Some(tree) = ast::UseTree::cast(node.clone()) {
            if tree.use_tree_list().is_none()
                && tree.star_token().is_none()
                && !use_tree_is_std_rooted(&tree)
                && let Some(bound) = use_tree_bound_name(&tree)
            {
                shadows.mark(&bound);
            }
        } else if let Some(macro_call) = ast::MacroCall::cast(node)
            && directives.len() <= max_directives
        {
            let Some(path) = macro_call.path() else {
                continue;
            };
            let Some(macro_kind) = embed_resource_macro_callee(&path) else {
                continue;
            };
            let call_range = macro_call.syntax().text_range();
            let call_start = path.syntax().text_range().start();
            directives.push(RustEmbedResourceDirective {
                line: line_index.line(call_start),
                literal_path: include_literal_path_from_macro_call(&macro_call),
                macro_kind,
                expression: slice_text(text, call_start, call_range.end()),
                unqualified: path.segments().count() == 1,
                shadowed: false,
            });
        }
    }
    directives.sort_by(|left, right| {
        left.line
            .cmp(&right.line)
            .then(left.expression.cmp(&right.expression))
    });
    EmbedFileScan {
        shadows,
        directives: Ok(directives),
    }
}

/// The name a leaf `use` tree binds: its `as` rename, or the last path
/// segment. `as _` binds nothing.
fn use_tree_bound_name(tree: &ast::UseTree) -> Option<String> {
    if let Some(rename) = tree.rename() {
        return rename
            .name()
            .map(|name| name.text().trim_start_matches("r#").to_string());
    }
    let segment = tree.path()?.segment()?;
    Some(
        segment
            .name_ref()?
            .text()
            .trim_start_matches("r#")
            .to_string(),
    )
}

/// Whether the full path of a leaf `use` tree starts at `std`, `core` or
/// `alloc`, joining the paths of enclosing nested trees.
fn use_tree_is_std_rooted(tree: &ast::UseTree) -> bool {
    let root = tree
        .syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .filter_map(|ancestor| ancestor.path())
        .last()
        .and_then(|path| {
            let mut first = path.clone();
            while let Some(qualifier) = first.qualifier() {
                first = qualifier;
            }
            first
                .segment()?
                .name_ref()
                .map(|name| name.text().to_string())
        });
    matches!(root.as_deref(), Some("std" | "core" | "alloc"))
}

/// Re-extract oracles from a promoted function with the parser-backed rules
/// used by ordinary Rust tests. Comments and string contents therefore cannot
/// become assertion evidence. `None` means the function text was not
/// parser-valid; callers may use their existing lexical fallback then.
pub(crate) fn parser_oracles_for_function(
    function_text: &str,
    function_start_line: usize,
) -> Option<Vec<OracleFact>> {
    // Pure in the text and start line; overlapping indexes of one diff run
    // re-extract the same helpers (#5363).
    super::run_memo::memoize(
        super::run_memo::Product::FunctionOracles,
        function_start_line,
        function_text,
        || parser_oracles_for_function_uncached(function_text, function_start_line),
    )
}

/// [`parser_oracles_for_function`] for many `(function_text, start_line)`
/// queries under the same memo key, the scope's misses computed on the rayon
/// pool (#12947).
pub(crate) fn parser_oracles_for_functions_many(
    functions: &[(&str, usize)],
) -> Vec<Option<Vec<OracleFact>>> {
    let queries = functions
        .iter()
        .map(|(source, start_line)| super::run_memo::MemoQuery {
            discriminator: *start_line,
            extra: "",
            source,
        })
        .collect::<Vec<_>>();
    super::run_memo::memoize_many_with(
        super::run_memo::Product::FunctionOracles,
        &queries,
        |query| parser_oracles_for_function_uncached(query.source, query.discriminator),
    )
}

fn parser_oracles_for_function_uncached(
    function_text: &str,
    function_start_line: usize,
) -> Option<Vec<OracleFact>> {
    let parse = parse_clean_source_file(function_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let line_index = LineIndex::new(function_text);
    // The re-parse holds only this function, so no file scope is visible.
    let mut oracles = extract_parser_oracles(
        &function,
        function_text,
        &line_index,
        DropInScope::Unknown,
        &LazyDecls::new(function_text),
    );
    let line_offset = function_start_line.saturating_sub(1);
    for oracle in &mut oracles {
        oracle.line += line_offset;
    }
    Some(oracles)
}

/// The 1-based line spans (relative to `function_text`) of the statements a
/// `cfg`/`cfg_attr` attribute gates inside the one function `function_text`
/// holds (#17761). `Some(vec![])` means the function carries no such
/// attribute. `None` means some `cfg` attribute is not a plain statement
/// attribute (the function's own, a signature, inner, nested-item or
/// tail-expression attribute) or the text does not parse cleanly, so the
/// function may not be the one that compiles and a caller must fail closed.
///
/// A gated statement may not run, so a caller that credits the function's
/// other statements must not count the facts on these lines.
///
/// Pure in the text, and asked once per test that calls the helper, so the
/// run memo keeps it (#8629).
pub(crate) fn cfg_gated_statement_lines(function_text: &str) -> Option<Vec<(usize, usize)>> {
    super::run_memo::memoize(
        super::run_memo::Product::CfgGatedStatements,
        0,
        function_text,
        || cfg_gated_statement_lines_uncached(function_text),
    )
}

fn cfg_gated_statement_lines_uncached(function_text: &str) -> Option<Vec<(usize, usize)>> {
    let parse = parse_clean_source_file(function_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let body_range = function.body()?.syntax().text_range();
    let line_index = LineIndex::new(function_text);
    let mut spans = Vec::new();
    for attribute in function.syntax().descendants().filter_map(ast::Attr::cast) {
        let compact: String = attribute
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        if !(compact.starts_with("#[cfg") || compact.starts_with("#![cfg")) {
            continue;
        }
        let parent = attribute.syntax().parent()?;
        if !body_range.contains_range(attribute.syntax().text_range())
            || ast::Item::can_cast(parent.kind())
        {
            return None;
        }
        let statement = parent
            .ancestors()
            .take_while(|node| node != function.syntax())
            .find(|node| matches!(node.kind(), SyntaxKind::EXPR_STMT | SyntaxKind::LET_STMT))?;
        // A gated early exit decides whether the ungated statements after it
        // run, so the helper is refused rather than partly credited.
        if statement.descendants().any(|node| {
            matches!(
                node.kind(),
                SyntaxKind::RETURN_EXPR
                    | SyntaxKind::TRY_EXPR
                    | SyntaxKind::BREAK_EXPR
                    | SyntaxKind::CONTINUE_EXPR
            )
        }) {
            return None;
        }
        let range = statement.text_range();
        spans.push((
            line_index.line(range.start()),
            line_index.line_for_range_end(range.end()),
        ));
    }
    Some(spans)
}

/// Module scope of a file's functions, keyed by (fn-token line, name) as
/// function and test facts record them.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(from = "ModuleItemScopesWire")]
pub(crate) struct ModuleItemScopes {
    /// Every fn that is a direct item of the file or of an inline
    /// `mod name { .. }`, mapped to the line span of its innermost inline
    /// module (`None` at the file's top level). A fn nested in another fn's
    /// body, or an associated fn, is absent: it is not visible module-wide.
    pub(crate) item_fns: BTreeMap<(usize, String), Option<(usize, usize)>>,
    /// Fns whose body holds a `use` item, which may shadow a module item.
    pub(crate) fns_with_local_use: std::collections::BTreeSet<(usize, String)>,
    /// Fns whose code may not run when called: an `async fn` (the call
    /// only builds a future) or a body holding a closure or `async` block.
    pub(crate) fns_with_deferred_code: std::collections::BTreeSet<(usize, String)>,
    /// Names each fn calls as a parsed single-segment free function
    /// (`check(..)`), outside macro arguments, strings, comments, closures,
    /// `async` blocks and nested `fn` items.
    pub(crate) direct_calls: BTreeMap<(usize, String), std::collections::BTreeSet<String>>,
    /// Fns carrying a `cfg` or `cfg_attr` attribute anywhere in their
    /// syntax (outer, inner `#![..]`, or on a statement), whitespace
    /// ignored: such a fn may not be the one that compiles.
    pub(crate) fns_with_cfg: std::collections::BTreeSet<(usize, String)>,
    /// Names each fn binds inside itself: every identifier pattern
    /// (parameters, `let`, `for`, `if let`, closure and match bindings)
    /// and every named node in its body (`const`, `static`, nested `fn`,
    /// tuple `struct`, enum variant, macro, and so on).
    pub(crate) bound_names: BTreeMap<(usize, String), std::collections::BTreeSet<String>>,
}

/// One row per fn, since JSON object keys cannot be `(line, name)` tuples.
#[derive(serde::Serialize, serde::Deserialize)]
struct ModuleItemScopesWire {
    fns: Vec<FnScopeWire>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FnScopeWire {
    line: usize,
    name: String,
    item: FnItemScope,
    local_use: bool,
    deferred_code: bool,
    cfg: bool,
    direct_calls: Option<BTreeSet<String>>,
    bound_names: Option<BTreeSet<String>>,
}

#[derive(serde::Serialize, serde::Deserialize)]
enum FnItemScope {
    /// Nested in another fn, or associated: not a module item.
    NotItem,
    TopLevel,
    Module {
        start: usize,
        end: usize,
    },
}

/// Reference encoder for the differential test: serde's `into` clones the
/// whole table, so the cache bytes come from the borrowing [`Serialize`] impl
/// below.
#[cfg(test)]
impl From<ModuleItemScopes> for ModuleItemScopesWire {
    fn from(scopes: ModuleItemScopes) -> Self {
        let mut keys: BTreeSet<(usize, String)> = BTreeSet::new();
        keys.extend(scopes.item_fns.keys().cloned());
        keys.extend(scopes.fns_with_local_use.iter().cloned());
        keys.extend(scopes.fns_with_deferred_code.iter().cloned());
        keys.extend(scopes.direct_calls.keys().cloned());
        keys.extend(scopes.fns_with_cfg.iter().cloned());
        keys.extend(scopes.bound_names.keys().cloned());
        let fns = keys
            .into_iter()
            .map(|key| FnScopeWire {
                item: match scopes.item_fns.get(&key) {
                    None => FnItemScope::NotItem,
                    Some(None) => FnItemScope::TopLevel,
                    Some(Some((start, end))) => FnItemScope::Module {
                        start: *start,
                        end: *end,
                    },
                },
                local_use: scopes.fns_with_local_use.contains(&key),
                deferred_code: scopes.fns_with_deferred_code.contains(&key),
                cfg: scopes.fns_with_cfg.contains(&key),
                direct_calls: scopes.direct_calls.get(&key).cloned(),
                bound_names: scopes.bound_names.get(&key).cloned(),
                line: key.0,
                name: key.1,
            })
            .collect();
        Self { fns }
    }
}

/// Borrowing twin of [`FnScopeWire`]; the field order is the wire format.
#[derive(serde::Serialize)]
struct FnScopeWireRef<'a> {
    line: usize,
    name: &'a str,
    item: FnItemScope,
    local_use: bool,
    deferred_code: bool,
    cfg: bool,
    direct_calls: Option<&'a BTreeSet<String>>,
    bound_names: Option<&'a BTreeSet<String>>,
}

impl serde::Serialize for ModuleItemScopes {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut keys: BTreeSet<&(usize, String)> = BTreeSet::new();
        keys.extend(self.item_fns.keys());
        keys.extend(self.fns_with_local_use.iter());
        keys.extend(self.fns_with_deferred_code.iter());
        keys.extend(self.direct_calls.keys());
        keys.extend(self.fns_with_cfg.iter());
        keys.extend(self.bound_names.keys());
        let fns: Vec<FnScopeWireRef<'_>> = keys
            .into_iter()
            .map(|key| FnScopeWireRef {
                line: key.0,
                name: &key.1,
                item: match self.item_fns.get(key) {
                    None => FnItemScope::NotItem,
                    Some(None) => FnItemScope::TopLevel,
                    Some(Some((start, end))) => FnItemScope::Module {
                        start: *start,
                        end: *end,
                    },
                },
                local_use: self.fns_with_local_use.contains(key),
                deferred_code: self.fns_with_deferred_code.contains(key),
                cfg: self.fns_with_cfg.contains(key),
                direct_calls: self.direct_calls.get(key),
                bound_names: self.bound_names.get(key),
            })
            .collect();
        let mut state = serializer.serialize_struct("ModuleItemScopesWire", 1)?;
        state.serialize_field("fns", &fns)?;
        state.end()
    }
}

impl From<ModuleItemScopesWire> for ModuleItemScopes {
    fn from(wire: ModuleItemScopesWire) -> Self {
        let mut scopes = Self::default();
        for row in wire.fns {
            let key = (row.line, row.name);
            match row.item {
                FnItemScope::NotItem => {}
                FnItemScope::TopLevel => {
                    scopes.item_fns.insert(key.clone(), None);
                }
                FnItemScope::Module { start, end } => {
                    scopes.item_fns.insert(key.clone(), Some((start, end)));
                }
            }
            if row.local_use {
                scopes.fns_with_local_use.insert(key.clone());
            }
            if row.deferred_code {
                scopes.fns_with_deferred_code.insert(key.clone());
            }
            if row.cfg {
                scopes.fns_with_cfg.insert(key.clone());
            }
            if let Some(called) = row.direct_calls {
                scopes.direct_calls.insert(key.clone(), called);
            }
            if let Some(bound) = row.bound_names {
                scopes.bound_names.insert(key, bound);
            }
        }
        scopes
    }
}

impl ModuleItemScopes {
    /// Keep only the call and binding names in `keep`. Same-file helper
    /// crediting only asks whether a name of one of the file's functions, or
    /// a name one of them calls, is called or bound, so the producer stores
    /// this compact form in the file-fact cache.
    pub(crate) fn retain_names(&mut self, keep: &std::collections::BTreeSet<&str>) {
        for names in self
            .direct_calls
            .values_mut()
            .chain(self.bound_names.values_mut())
        {
            names.retain(|name| keep.contains(name.as_str()));
        }
    }
}

/// The module scopes of `text`'s functions. `None` when the file does not
/// parse cleanly, so a caller that needs module scope fails closed.
pub(crate) fn module_item_scopes(text: &str) -> Option<ModuleItemScopes> {
    let parse = parse_clean_source_file(text)?;
    Some(module_item_scopes_in(&parse.tree(), &LineIndex::new(text)))
}

/// [`module_item_scopes`] over a tree the caller already parsed cleanly.
pub(crate) fn module_item_scopes_in(
    source: &ast::SourceFile,
    line_index: &LineIndex,
) -> ModuleItemScopes {
    let mut scopes = ModuleItemScopes::default();
    for function in source.syntax().descendants().filter_map(ast::Fn::cast) {
        let (Some(name), Some(fn_token)) = (function.name(), function.fn_token()) else {
            continue;
        };
        let key = (
            line_index.line(fn_token.text_range().start()),
            name.text().to_string(),
        );
        let body = function.body();
        let body_range = body.as_ref().map(|body| body.syntax().text_range());
        let mut has_cfg = false;
        let mut bound = Vec::new();
        let mut local_use = false;
        let mut deferred = body.is_some() && function.async_token().is_some();
        let mut called = Vec::new();
        // Keep descendant (not just immediate-child) semantics: nested
        // attributes and bindings still belong to the enclosing summary.
        // Body-only facts exclude signature nodes. Direct calls retain the
        // existing nested-fn/closure/async boundary check below.
        for node in function.syntax().descendants() {
            if !has_cfg && let Some(attribute) = ast::Attr::cast(node.clone()) {
                let compact: String = attribute
                    .syntax()
                    .text()
                    .to_string()
                    .chars()
                    .filter(|character| !character.is_whitespace())
                    .collect();
                has_cfg = compact.starts_with("#[cfg") || compact.starts_with("#![cfg");
            }
            if &node != function.syntax()
                && let Some(name) =
                    ast::AnyHasName::cast(node.clone()).and_then(|named| named.name())
            {
                bound.push(name.text().to_string());
            }
            if body_range.is_none_or(|range| !range.contains_range(node.text_range())) {
                continue;
            }
            local_use |= ast::Use::can_cast(node.kind());
            if !deferred {
                deferred = ast::ClosureExpr::can_cast(node.kind())
                    || ast::BlockExpr::cast(node.clone())
                        .is_some_and(|block| block.async_token().is_some());
            }
            if let (Some(body), Some(call)) = (&body, ast::CallExpr::cast(node))
                && !enclosed_by_nested_fn_like(call.syntax(), body)
                && let Some(ast::Expr::PathExpr(path)) = call.expr()
                && let Some(path) = path.path()
                && path.qualifier().is_none()
                && let Some(name) = path.segment().and_then(|segment| segment.name_ref())
            {
                called.push(name.text().to_string());
            }
        }
        if has_cfg {
            scopes.fns_with_cfg.insert(key.clone());
        }
        scopes
            .bound_names
            .insert(key.clone(), bound.into_iter().collect());
        if body.is_some() {
            if local_use {
                scopes.fns_with_local_use.insert(key.clone());
            }
            if deferred {
                scopes.fns_with_deferred_code.insert(key.clone());
            }
            scopes
                .direct_calls
                .insert(key.clone(), called.into_iter().collect());
        }
        let Some(parent) = function.syntax().parent() else {
            continue;
        };
        let module = match parent.kind() {
            ra_ap_syntax::SyntaxKind::SOURCE_FILE => None,
            ra_ap_syntax::SyntaxKind::ITEM_LIST => {
                match parent.parent().and_then(ast::Module::cast) {
                    Some(module) => {
                        let range = module.syntax().text_range();
                        Some((
                            line_index.line(range.start()),
                            line_index.line_for_range_end(range.end()),
                        ))
                    }
                    None => continue,
                }
            }
            _ => continue,
        };
        scopes.item_fns.insert(key, module);
    }
    scopes
}

/// How many times the first `fn` item in `fn_text` binds `name`: every
/// named node inside it (parameter and `let`/`for`/`if let`/closure/match
/// identifier patterns, nested items), the fn's own name excluded. `None`
/// when the text does not parse cleanly or holds no `fn`, so a caller that
/// needs an exact binding count fails closed. Identifiers bound inside a
/// macro invocation's token tree are not parsed patterns and are not
/// counted here; callers keep a lexical scan for those.
pub(crate) fn fn_name_binding_count(fn_text: &str, name: &str) -> Option<usize> {
    fn_name_binding_count_before(fn_text, name, fn_text.len())
}

/// As above, except a pattern after `at` cannot bind the name at that site.
/// Item bindings remain visible throughout their block.
pub(crate) fn fn_name_binding_count_before(fn_text: &str, name: &str, at: usize) -> Option<usize> {
    thread_local! {
        static BINDINGS: BodyMemo<Option<Rc<FnNameBindings>>> = const { BodyMemo::new() };
    }
    let bindings = BINDINGS
        .with(|memo| memo.get_or_read(fn_text, "", || fn_name_bindings(fn_text).map(Rc::new)))?;
    Some(bindings.get(name).map_or(0, |sites| {
        sites
            .iter()
            .filter(|pattern| pattern.is_none_or(|start| start < at))
            .count()
    }))
}

/// Every name bound inside a function: per name, one entry per binding, with
/// the start of the pattern when an identifier pattern binds it.
type FnNameBindings = HashMap<String, Vec<Option<usize>>>;

/// The bindings of the first `fn` item in `fn_text`, read in one walk. A long
/// test is asked about each of its locals, and a walk per name made its cost
/// grow with the square of its length.
fn fn_name_bindings(fn_text: &str) -> Option<FnNameBindings> {
    let parse = parse_clean_source_file(fn_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let mut bindings = FnNameBindings::new();
    for node in function
        .syntax()
        .descendants()
        .filter(|node| node != function.syntax())
    {
        let pattern =
            ast::IdentPat::can_cast(node.kind()).then(|| usize::from(node.text_range().start()));
        if let Some(name) = ast::AnyHasName::cast(node).and_then(|named| named.name()) {
            bindings
                .entry(name.text().to_string())
                .or_default()
                .push(pattern);
        }
    }
    Some(bindings)
}

/// Whether a macro path names the standard `include!` builtin (including `r#include`
/// and `std`/`core`/`alloc`-qualified spellings handled elsewhere in module-tree scans).
pub(super) fn include_macro_callee_is_include(path: &ast::Path) -> bool {
    let mut callee = path.syntax().text().to_string();
    callee = callee.trim_start_matches("::").to_string();
    for prefix in ["std::", "core::", "alloc::"] {
        if let Some(rest) = callee.strip_prefix(prefix) {
            callee = rest.to_string();
            break;
        }
    }
    callee.trim_start_matches("r#") == "include"
}

fn embed_resource_macro_callee(path: &ast::Path) -> Option<RustEmbedResourceMacro> {
    let mut callee = path.syntax().text().to_string();
    callee = callee.trim_start_matches("::").to_string();
    for prefix in ["std::", "core::", "alloc::"] {
        if let Some(rest) = callee.strip_prefix(prefix) {
            callee = rest.to_string();
            break;
        }
    }
    callee = callee.trim_start_matches("r#").to_string();
    match callee.as_str() {
        "include_str" => Some(RustEmbedResourceMacro::IncludeStr),
        "include_bytes" => Some(RustEmbedResourceMacro::IncludeBytes),
        _ => None,
    }
}

pub(super) fn include_literal_path_from_macro_call(call: &ast::MacroCall) -> Option<PathBuf> {
    let tree = call.token_tree()?;
    let tokens: Vec<_> = tree
        .syntax()
        .children_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let (open, rest) = tokens.split_first()?;
    let close = match open.kind() {
        SyntaxKind::L_PAREN => SyntaxKind::R_PAREN,
        SyntaxKind::L_CURLY => SyntaxKind::R_CURLY,
        SyntaxKind::L_BRACK => SyntaxKind::R_BRACK,
        _ => return None,
    };
    let (literal, tail) = rest.split_first()?;
    if literal.kind() != SyntaxKind::STRING {
        return None;
    }
    if tail.iter().any(|token| token.kind() != close) {
        return None;
    }
    parse_rust_string_literal(literal.text()).map(PathBuf::from)
}

pub(super) fn parse_rust_string_literal(literal: &str) -> Option<String> {
    if let Some(body) = literal
        .strip_prefix('"')
        .and_then(|body| body.strip_suffix('"'))
    {
        let mut decoded = String::new();
        let mut chars = body.chars();
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                decoded.push(ch);
                continue;
            }
            match chars.next()? {
                '\\' => decoded.push('\\'),
                '"' => decoded.push('"'),
                'n' => decoded.push('\n'),
                'r' => decoded.push('\r'),
                't' => decoded.push('\t'),
                '0' => decoded.push('\0'),
                _ => return None,
            }
        }
        return Some(decoded);
    }

    let hash_count = literal
        .strip_prefix('r')?
        .chars()
        .take_while(|ch| *ch == '#')
        .count();
    let prefix_len = 1 + hash_count;
    let suffix = format!("\"{}", "#".repeat(hash_count));
    let body = literal.get(prefix_len..)?.strip_prefix('"')?;
    body.strip_suffix(&suffix).map(ToString::to_string)
}

impl RustSyntaxAdapter for RaRustSyntaxAdapter {
    fn summarize_file(&self, path: &Path, text: &str) -> Result<FileFacts, String> {
        summarize_file_with_parser(path, text)
    }

    fn changed_nodes(
        &self,
        functions: crate::analysis::facts::FactSlice<'_, crate::analysis::facts::FunctionFact>,
        ranges: &[TextRange],
    ) -> Vec<SyntaxNodeFact> {
        owner_changed_nodes(functions, ranges)
    }
}

pub fn summarize_file_with_parser(path: &Path, text: &str) -> Result<FileFacts, String> {
    summarize_file_with_collectors(
        path,
        &text_as_read(text),
        module_item_scopes_in,
        extract_parser_probe_shapes,
    )
}

/// The text ripr reads for a Rust file: its own, except that a test which
/// binds a function to a local reads as if it called the function by its path
/// (RIPR-SPEC-0197, #21498). Lines keep their numbers, and production functions
/// keep their byte places. Whoever compares an indexed
/// source with the file on disk puts the disk text through this first.
pub(in crate::analysis) fn text_as_read(text: &str) -> std::borrow::Cow<'_, str> {
    if !super::function_locals::may_bind_a_function(text) || rust_nesting_refusal(text).is_some() {
        return text.into();
    }
    let (parse, error_count) = super::nesting::parse_source_file_checked(text);
    if error_count != 0 {
        return text.into();
    }
    super::function_locals::with_function_locals_named(
        &parse.tree(),
        text,
        has_test_attribute,
        is_cfg_test_module_member,
    )
    .map_or(text.into(), Into::into)
}

#[cfg(test)]
fn summarize_file_with_item_scopes(
    path: &Path,
    text: &str,
    collect_scopes: impl FnOnce(&ast::SourceFile, &LineIndex) -> ModuleItemScopes,
) -> Result<FileFacts, String> {
    summarize_file_with_collectors(path, text, collect_scopes, extract_parser_probe_shapes)
}

#[cfg(test)]
fn summarize_file_with_probe_shapes(
    path: &Path,
    text: &str,
    extract_probe_shapes: impl Fn(&ast::Fn, &str, &Arc<str>, &LineIndex) -> Vec<ProbeShapeFact>,
) -> Result<FileFacts, String> {
    summarize_file_with_collectors(path, text, module_item_scopes_in, extract_probe_shapes)
}

fn summarize_file_with_collectors(
    path: &Path,
    text: &str,
    collect_scopes: impl FnOnce(&ast::SourceFile, &LineIndex) -> ModuleItemScopes,
    extract_probe_shapes: impl Fn(&ast::Fn, &str, &Arc<str>, &LineIndex) -> Vec<ProbeShapeFact>,
) -> Result<FileFacts, String> {
    if let Some(reason) = rust_nesting_refusal(text) {
        return Err(reason);
    }
    let (parse, error_count) = super::nesting::parse_source_file_checked(text);
    if error_count != 0 {
        return Err(format!("parser reported {error_count} syntax errors"));
    }

    let source = parse.tree();
    let line_index = LineIndex::new(text);
    // Built on the first assertion that needs it, then shared by the file:
    // rebuilding per function masks the whole file again.
    let file_decls = LazyDecls::new(text);
    // #5415 step 2: one allocation for the file; bodies and shape snippets
    // below share spans of it instead of copying substrings.
    let shared_source: Arc<str> = Arc::from(text);
    let empty_invocations = super::owner_pin::empty_local_macro_invocation_ranges(source.syntax());
    let module_declarations = module_declaration_facts(&source, &line_index);
    let mut functions = Vec::new();
    let mut tests = Vec::new();
    let mut file_returns = Vec::new();
    let mut file_literals = Vec::new();
    let mut file_probe_shapes = Vec::new();
    let path_buf = path.to_path_buf();

    for function in source.syntax().descendants().filter_map(ast::Fn::cast) {
        let Some(name) = function.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let fn_start = function
            .fn_token()
            .map(|token| token.text_range().start())
            .unwrap_or_else(|| function.syntax().text_range().start());
        let fn_end = function.syntax().text_range().end();
        let start_line = line_index.line(fn_start);
        let end_line = line_index.line_for_range_end(fn_end);
        let body = slice_text(text, fn_start, fn_end);
        // Keep the original function body as source authority. Only call
        // evidence excludes known-empty invocations, including their bytes on
        // a mixed line that later argument/activation readers consume.
        let call_offset = u32::from(fn_start) as usize;
        let call_end = u32::from(fn_end) as usize;
        let call_body = crate::analysis::extract::property_macros::mask_evidence_ranges(
            &body,
            empty_invocations
                .iter()
                .filter(|range| range.start >= call_offset && range.end <= call_end)
                .map(|range| range.start - call_offset..range.end - call_offset),
        );
        let calls = extract_call_facts(&call_body, start_line);
        let returns = extract_return_facts(&body, start_line);
        let literals = extract_literal_facts(&body, start_line);
        let probe_shapes = extract_probe_shapes(&function, text, &shared_source, &line_index);
        // A helper gated directly on test or inside a test-required module is test
        // infrastructure even when it has no `#[test]` attribute. Classify
        // that role at the producer boundary so diff probes, seam inventory,
        // evidence relation, and every downstream renderer consume the same
        // fact instead of re-inferring it independently. The typed role
        // (#3531) keeps the executable-test and evidence-only helper
        // meanings apart instead of collapsing both into one bit.
        let has_test_attribute = has_test_attribute(&function);
        let source_role = if has_test_attribute {
            FunctionSourceRole::TestAttribute
        } else if cfg_predicates::attributes_require_test(
            function
                .attrs()
                .map(|attr| attr.syntax().text().to_string()),
        ) || is_cfg_test_module_member(&function)
        {
            FunctionSourceRole::CfgTestModule
        } else {
            FunctionSourceRole::Production
        };
        let attrs = collect_attr_syntax(&function);
        // #3727 Slice A: parser-backed test-body shadow facts. Nested `fn`
        // item names and `let` binding facts over this function's body,
        // body-relative (relative to the `fn` keyword line, which is also
        // where the stored `body` slice starts). The lexical fallback
        // producer leaves both fields empty; on parser-backed files an
        // empty set is a real "no definition" result.
        let (nested_fn_names, let_bindings) =
            collect_body_shadow_facts(&function, &|offset| line_index.line(offset), start_line);

        file_returns.extend(returns.clone());
        file_literals.extend(literals.clone());
        file_probe_shapes.extend(probe_shapes);

        let shared_calls = SharedFactSlice::from_vec(calls);
        let shared_literals = SharedFactSlice::from_vec(literals);
        let shared_attrs = SharedFactSlice::from_vec(attrs.clone());
        let shared_nested_fn_names = SharedFactSlice::from_vec(nested_fn_names.clone());
        let shared_let_bindings = SharedFactSlice::from_vec(let_bindings.clone());
        let shared_body =
            SourceText::shared_or_owned(&shared_source, u32::from(fn_start) as usize, &body);

        let function_fact = FunctionFact {
            id: parser_symbol_id(path, &function, &name),
            name: name.clone(),
            file: path_buf.clone(),
            start_line,
            end_line,
            body: shared_body.clone(),
            calls: shared_calls.clone(),
            returns: returns.clone(),
            literals: shared_literals.clone(),
            source_role,
            attrs: shared_attrs.clone(),
            impl_attrs: collect_impl_attr_syntax(&function),
            nested_fn_names: shared_nested_fn_names.clone(),
            let_bindings: shared_let_bindings.clone(),
            item: function_item_fact(&function),
            impl_context: function_impl_context(&function),
        };

        if has_test_attribute {
            tests.push(TestFact {
                name,
                file: path_buf.clone(),
                start_line,
                end_line,
                body: shared_body,
                calls: shared_calls,
                assertions: {
                    let mut assertions = extract_parser_oracles(
                        &function,
                        text,
                        &line_index,
                        DropInScope::WholeFile,
                        &file_decls,
                    );
                    assertions.extend(arrow_row_oracles_for_fn(&attrs, &function, start_line));
                    assertions
                },
                literals: shared_literals,
                attrs: shared_attrs,
                nested_fn_names: shared_nested_fn_names,
                let_bindings: shared_let_bindings,
                generated: None,
            });
        }

        functions.push(function_fact);
    }

    disambiguate_duplicate_symbol_ids(&mut functions);

    file_returns.sort_by(|a, b| a.line.cmp(&b.line).then(a.text.cmp(&b.text)));
    file_returns.dedup_by(|a, b| a.line == b.line && a.text == b.text);
    file_literals.sort_by(|a, b| a.line.cmp(&b.line).then(a.value.cmp(&b.value)));
    file_literals.dedup_by(|a, b| a.line == b.line && a.value == b.value);
    file_probe_shapes.sort_by(|a, b| {
        a.start_line
            .cmp(&b.start_line)
            .then(a.end_line.cmp(&b.end_line))
            .then(a.kind.as_str().cmp(b.kind.as_str()))
            .then(a.text.cmp(&b.text))
    });
    file_probe_shapes.dedup_by(|a, b| {
        a.start_line == b.start_line
            && a.end_line == b.end_line
            && a.kind == b.kind
            && a.text == b.text
    });
    retain_probe_shapes_outside_test_bodies(&mut file_probe_shapes, &functions);

    let mut item_scopes = collect_scopes(&source, &line_index);
    let keep: std::collections::BTreeSet<&str> = functions
        .iter()
        .flat_map(|function: &FunctionFact| {
            std::iter::once(function.name.as_str())
                .chain(function.calls.iter().map(|call| call.name.as_str()))
        })
        .collect();
    item_scopes.retain_names(&keep);

    Ok(FileFacts {
        path: path_buf,
        functions,
        tests,
        returns: file_returns,
        literals: file_literals,
        probe_shapes: file_probe_shapes,
        used_lexical_fallback: false,
        module_declarations,
        unresolved_property_macros: property_macros::unresolved_property_macros(
            &source,
            &line_index,
        ),
        verus_guard_facts: crate::analysis::verus::verus_guard_facts(shared_source.as_ref()),
        role_provenance: SourceRoleProvenance::default(),
        source: shared_source,
        item_scopes: Some(Box::new(item_scopes)),
        macro_candidates: Some(Box::new(super::owner_pin::macro_binding_candidates(
            &source,
        ))),
        external_docs: Some(super::external_docs::parsed_source_includes_external_docs(
            text, &source,
        )),
        constant_syntax: Some(super::constant_items::constant_syntax(text, &source)),
    })
}

/// Extracts the file's top-level out-of-line `mod name;` declarations (#3533).
///
/// This is the producer side of the module composition edge: each fact carries
/// the declared name, the `#[path]` target shape, and the cfg-test requirement
/// classified once through the shared `cfg_predicates` authority (#3530).
///
/// Deliberately not captured here (typed fail-closed status quo, no composed
/// role is granted from them):
/// - inline `mod name { ... }` bodies — their members are classified by the
///   same-file cfg-test membership walk;
/// - out-of-line declarations that are items of an inline module — cross-file
///   resolution through inline nesting has no producer yet.
///
/// A literal `#[path] mod` in a block (`fn f() { #[path = "..."] mod inner;
/// }`) is recorded with [`ModuleDeclarationFact::block_level`], and with the
/// inline modules around the block, so downstream readers refuse libtest
/// credit for the file it names (#19920, #19984). It is dropped again when
/// the item tree of the same source file loads that file too (#19985).
///
/// The lexical fallback producer emits no module declarations at all: without
/// a parse, the facts layer cannot see declarations, and guessing from line
/// text would re-create the drifted-matcher family #3530 removed.
fn module_declaration_facts(
    source: &SourceFile,
    line_index: &LineIndex,
) -> Vec<ModuleDeclarationFact> {
    let mut declarations = Vec::new();
    let mut item_level_nested_targets = BTreeSet::new();
    for module in source.syntax().descendants().filter_map(ast::Module::cast) {
        // Out-of-line only: `mod name;` carries no item list.
        if module.item_list().is_some() {
            continue;
        }
        let Some(name) = module.name() else {
            continue;
        };
        let line = module
            .mod_token()
            .map(|token| line_index.line(token.text_range().start()))
            .unwrap_or_else(|| line_index.line(module.syntax().text_range().start()));
        let attributes = module
            .attrs()
            .map(|attr| attr.syntax().text().to_string())
            .collect::<Vec<_>>();
        let path_target = path_target_from_attributes(&attributes);
        let (block_level, block_inline) = match enclosing_inline_modules(&module) {
            // A top-level item: the one shape composition grants a role from.
            Some(inline) if inline.is_empty() => (false, Vec::new()),
            // An item of an inline module. Not recorded; a literal `#[path]`
            // there still names a file the item tree loads, which a
            // block-level declaration of the same file must not hide.
            Some(_) => {
                // Counted only when the load is certain: no enclosing inline
                // module moves the directory, and neither the declaration
                // nor a module around it carries a `cfg` other than a plain
                // `#[cfg(test)]`, which every libtest build satisfies.
                if !declared_under_a_cfg(&module)
                    && let Some(inline) = block_inline_modules(&module)
                {
                    match &path_target {
                        ModulePathTarget::Literal(literal) => {
                            item_level_nested_targets
                                .extend(module_relative_target(&inline, literal));
                        }
                        // `mod s;` loads `s.rs` or `s/mod.rs` there; rustc
                        // refuses a module with both.
                        ModulePathTarget::Default => {
                            let stem = name.text().trim_start_matches("r#").to_string();
                            item_level_nested_targets
                                .extend(module_relative_target(&inline, &format!("{stem}.rs")));
                            item_level_nested_targets
                                .extend(module_relative_target(&inline, &format!("{stem}/mod.rs")));
                        }
                        ModulePathTarget::Unknown => {}
                    }
                }
                continue;
            }
            // In a block. Only a literal `#[path]` loads a file from there,
            // and only when no enclosing inline module moves the directory.
            None => {
                if !matches!(path_target, ModulePathTarget::Literal(_)) {
                    continue;
                }
                let Some(inline) = block_inline_modules(&module) else {
                    continue;
                };
                (true, inline)
            }
        };
        declarations.push(ModuleDeclarationFact {
            name: name.text().to_string(),
            line,
            path_target,
            requires_test: cfg_predicates::attributes_require_test(
                attributes.iter().map(String::as_str),
            ),
            cfg_guard: simple_cfg_guard(&attributes),
            block_level,
            block_inline,
        });
    }
    // A block-level declaration adds no loader to a file the item tree of
    // this same source file also loads (#19985): the file then reads as it
    // does without the block. The two are compared by the file they name,
    // not by their spelling, because the same literal names different files
    // at the top level and inside an inline module (#19984). A top-level
    // literal that climbs out with `..` is compared by spelling alone.
    let item_level_targets = declarations
        .iter()
        .filter(|declaration| !declaration.block_level)
        .filter_map(|declaration| match &declaration.path_target {
            ModulePathTarget::Literal(literal) => Some(literal.clone()),
            ModulePathTarget::Default | ModulePathTarget::Unknown => None,
        })
        .collect::<Vec<_>>();
    let top_level_targets = item_level_targets
        .iter()
        .filter_map(|literal| module_relative_target(&[], literal))
        .collect::<BTreeSet<_>>();
    let top_level_spellings = item_level_targets
        .iter()
        .map(|literal| normalized_path_literal(literal))
        .collect::<BTreeSet<_>>();
    declarations.retain(|declaration| {
        if !declaration.block_level {
            return true;
        }
        let ModulePathTarget::Literal(literal) = &declaration.path_target else {
            return true;
        };
        match module_relative_target(&declaration.block_inline, literal) {
            // Below the module directory: every item-level target there is
            // comparable. A top-level one is beside the file, which is the
            // module directory only for a crate root, a `mod.rs` or a file
            // loaded through `#[path]`; elsewhere the two differ and the
            // block-level declaration is kept by the composition pass.
            Some(target) if !declaration.block_inline.is_empty() => {
                !item_level_nested_targets.contains(&target)
            }
            Some(target) => !top_level_targets.contains(&target),
            None => {
                !(declaration.block_inline.is_empty()
                    && top_level_spellings.contains(&normalized_path_literal(literal)))
            }
        }
    });
    declarations.sort_by(|left, right| left.line.cmp(&right.line).then(left.name.cmp(&right.name)));
    declarations.dedup();
    declarations
}

/// Whether the declaration, or an inline module around it, carries a `cfg`
/// other than exactly `#[cfg(test)]`, or a `cfg_attr` that can add a `cfg`
/// or a `path`. Read from the attribute's own name, so a `#[path]` whose
/// file is called `cfg_helpers.rs` is not one.
fn declared_under_a_cfg(module: &ast::Module) -> bool {
    module
        .syntax()
        .ancestors()
        .filter_map(ast::Module::cast)
        .any(|enclosing| {
            // Inner attributes (`#![cfg(..)]`) sit on the item list.
            let inner = enclosing
                .item_list()
                .into_iter()
                .flat_map(|items| items.attrs().collect::<Vec<_>>());
            enclosing.attrs().chain(inner).any(|attr| {
                let text = attr
                    .syntax()
                    .text()
                    .to_string()
                    .split_whitespace()
                    .collect::<String>()
                    .replacen("#![", "#[", 1);
                // The attribute's name is the identifier after `#[`.
                let Some(body) = text.strip_prefix("#[") else {
                    return true;
                };
                let name = body
                    .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '#'))
                    .next()
                    .unwrap_or_default();
                match cfg_predicates::rust_ident_name(name) {
                    "cfg" => text != "#[cfg(test)]",
                    "cfg_attr" => {
                        let rest = &body[name.len()..];
                        rest.contains("cfg") || rest.contains("path")
                    }
                    // A name this cannot read may be either.
                    "" => true,
                    _ => false,
                }
            })
        })
}

/// Lexically resolves `.` and `..` segments of a `/`-separated path literal,
/// so two spellings of one target compare equal. A leading `..` that cannot
/// be resolved lexically is kept, and a leading slash is kept so an absolute
/// literal never compares equal to a relative one (#20040).
fn normalized_path_literal(literal: &str) -> String {
    let leading_slash = literal.starts_with(['/', '\\']);
    let mut parts: Vec<&str> = Vec::new();
    for part in literal.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else {
                    parts.push(part);
                }
            }
            _ => parts.push(part),
        }
    }
    if leading_slash {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    }
}

/// The file a literal `#[path]` names, relative to the directory the
/// enclosing inline modules start from: the inline module names, then the
/// literal, with `.` and `..` folded. `None` when the literal is absolute,
/// spells a backslash or climbs above that directory.
fn module_relative_target(inline: &[String], literal: &str) -> Option<PathBuf> {
    if literal.contains('\\') {
        return None;
    }
    let mut target = PathBuf::new();
    let mut depth = 0usize;
    for segment in inline {
        target.push(segment);
        depth += 1;
    }
    for component in Path::new(literal).components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::Normal(part) => {
                target.push(part);
                depth += 1;
            }
            std::path::Component::ParentDir => {
                if depth == 0 {
                    return None;
                }
                target.pop();
                depth -= 1;
            }
            std::path::Component::RootDir | std::path::Component::Prefix(_) => return None,
        }
    }
    (depth > 0).then_some(target)
}

/// Returns `(X, negated)` when the attributes contain exactly one cfg-like
/// attribute and it is `#[cfg(X)]` or `#[cfg(not(X))]` with `X` a bare
/// identifier or `ident = "literal"`. Anything else (`cfg_attr`, compound
/// predicates, several cfg attributes) returns `None` so exclusivity is never
/// inferred from a shape this function does not fully understand.
fn simple_cfg_guard(attributes: &[String]) -> Option<(String, bool)> {
    let compact = |attribute: &String| -> String {
        let mut out = String::new();
        let mut in_string = false;
        for ch in attribute.chars() {
            if ch == '"' {
                in_string = !in_string;
            }
            if in_string || !ch.is_whitespace() {
                out.push(ch);
            }
        }
        out
    };
    let mut cfgs = attributes.iter().map(compact).filter(|text| {
        text.starts_with("#[cfg") || text.starts_with("#![cfg") || text.contains("cfg_attr")
    });
    let only = cfgs.next()?;
    // An escape could hide a quote from the whitespace normalizer above;
    // fail closed on any backslash in a cfg-like attribute.
    if only.contains('\\') {
        return None;
    }
    if cfgs.next().is_some() {
        return None;
    }
    let body = only.strip_prefix("#[cfg(")?.strip_suffix(")]")?;
    let (predicate, negated) = match body.strip_prefix("not(") {
        Some(inner) => (inner.strip_suffix(')')?, true),
        None => (body, false),
    };
    // Punctuation inside a quoted `name = "value"` literal is data, not a
    // Boolean operator; a bare predicate must be a plain identifier. Any
    // escape or inner quote in the literal fails closed.
    let simple = match predicate.split_once('=') {
        Some((name, value)) => {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| crate::analysis::is_name_letter(c) || c == '_')
                && value.len() >= 2
                && value.starts_with('"')
                && value.ends_with('"')
                && !value[1..value.len() - 1].contains(['"', '\\'])
        }
        None => {
            !predicate.is_empty()
                && predicate
                    .chars()
                    .all(|c| crate::analysis::is_name_letter(c) || c == '_')
        }
    };
    simple.then(|| (predicate.to_string(), negated))
}

/// Collects the parser-backed test-body shadow facts for one function
/// (#3727 Slice A): the names of `fn` items nested inside the function's
/// body, and one [`LetBindingFact`] per whole-word name in every
/// initialized `let` binding's pattern, line-relative to the function's
/// `fn` keyword line.
///
/// The semantics are deliberately scanner-equivalent at line granularity
/// (see `analysis::extract::shadow`): a nested `fn <callee>` item is
/// hoisted and defeats the whole body, and a binding defeats uses at and
/// after its own body-relative line. No scope extents, no columns. The
/// pattern names are extracted with the shared lexical authority's
/// whole-word vocabulary (`extract_pattern_words`), so the fact-derived
/// decisions equal the lexical scanners' decisions on the same masked body
/// for realistic Rust — the equivalence battery in this module pins it.
///
fn unraw_identifier(text: &str) -> &str {
    text.strip_prefix("r#").unwrap_or(text)
}

pub(super) fn push_pattern_binding_names(pat: &ast::Pat, names: &mut Vec<String>) {
    match pat {
        ast::Pat::IdentPat(ident) => {
            if let Some(name) = ident.name() {
                names.push(unraw_identifier(name.text()).to_string());
            }
            if let Some(sub) = ident.pat() {
                push_pattern_binding_names(&sub, names);
            }
        }
        ast::Pat::TuplePat(tuple) => {
            for field in tuple.fields() {
                push_pattern_binding_names(&field, names);
            }
        }
        ast::Pat::TupleStructPat(tuple) => {
            for field in tuple.fields() {
                push_pattern_binding_names(&field, names);
            }
        }
        ast::Pat::RecordPat(record) => {
            if let Some(field_list) = record.record_pat_field_list() {
                for field in field_list.fields() {
                    if let Some(pat) = field.pat() {
                        push_pattern_binding_names(&pat, names);
                    }
                }
            }
        }
        ast::Pat::RefPat(reference) => {
            if let Some(pat) = reference.pat() {
                push_pattern_binding_names(&pat, names);
            }
        }
        ast::Pat::BoxPat(boxed) => {
            if let Some(pat) = boxed.pat() {
                push_pattern_binding_names(&pat, names);
            }
        }
        ast::Pat::OrPat(or_pat) => {
            for pat in or_pat.pats() {
                push_pattern_binding_names(&pat, names);
            }
        }
        ast::Pat::SlicePat(slice) => {
            for pat in slice.pats() {
                push_pattern_binding_names(&pat, names);
            }
        }
        ast::Pat::ParenPat(paren) => {
            if let Some(pat) = paren.pat() {
                push_pattern_binding_names(&pat, names);
            }
        }
        _ => {}
    }
}

/// The identifiers a `let` pattern text actually binds (not struct field
/// labels). Falls back to whole-word extraction when the text does not parse.
pub(crate) fn let_pattern_binding_names(pattern: &str) -> Vec<String> {
    let wrapped = format!("fn __ripr_let_pat_names__() {{ let {pattern} = (); }}");
    let Some(parse) = parse_clean_source_file(&wrapped) else {
        return extract_pattern_words(pattern);
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return extract_pattern_words(pattern);
    };
    let Some(let_stmt) = function.syntax().descendants().find_map(ast::LetStmt::cast) else {
        return extract_pattern_words(pattern);
    };
    let Some(pat) = let_stmt.pat() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    push_pattern_binding_names(&pat, &mut names);
    names.sort();
    names.dedup();
    names
}

/// Every call of a bare name in `function`, macro arguments included: not a
/// method or a path's last segment. The flag is false for text that does not
/// run as written (`stringify!`), per `in_token_tree`.
fn bare_call_sites(
    function: &ast::Fn,
    in_token_tree: &impl Fn(&ra_ap_syntax::SyntaxToken) -> bool,
) -> Vec<(String, SourceRange, bool)> {
    function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|inner| inner.kind() == ra_ap_syntax::SyntaxKind::IDENT)
        .filter(|inner| {
            let mut before = inner.prev_token();
            while let Some(current) = before {
                if !current.kind().is_trivia() {
                    return !matches!(
                        current.kind(),
                        ra_ap_syntax::SyntaxKind::DOT | ra_ap_syntax::SyntaxKind::COLON2
                    );
                }
                before = current.prev_token();
            }
            true
        })
        .filter(|inner| {
            let mut after = inner.next_token();
            while let Some(current) = after {
                if !current.kind().is_trivia() {
                    return current.kind() == ra_ap_syntax::SyntaxKind::L_PAREN;
                }
                after = current.next_token();
            }
            false
        })
        .map(|inner| {
            (
                inner.text().trim_start_matches("r#").to_string(),
                inner.text_range(),
                in_token_tree(&inner),
            )
        })
        .collect()
}

/// The names bound by patterns that scope to part of a body, each with the
/// range it holds over. `to_outer` maps a range start or end under `root`
/// back to the function's own tree; macro arguments that read as Rust are
/// parsed again and walked the same way.
fn collect_scoped_pattern_bindings(
    root: &ra_ap_syntax::SyntaxNode,
    to_outer: &dyn Fn(TextSize) -> TextSize,
    found: &mut Vec<(SourceRange, String)>,
) {
    let mut push = |pat: Option<ast::Pat>, start: TextSize, end: TextSize| {
        let Some(pat) = pat else {
            return;
        };
        let mut names = Vec::new();
        push_pattern_binding_names(&pat, &mut names);
        names.sort();
        names.dedup();
        let scope = SourceRange::new(to_outer(start), to_outer(end));
        found.extend(names.into_iter().map(|name| (scope, name)));
    };
    let mut macro_arguments = Vec::new();
    for node in root.descendants() {
        if let Some(param) = ast::Param::cast(node.clone()) {
            let Some(owner) = node.parent().and_then(|list| list.parent()) else {
                continue;
            };
            let body = ast::ClosureExpr::cast(owner.clone())
                .and_then(|closure| closure.body())
                .map(|body| body.syntax().text_range())
                .or_else(|| {
                    ast::Fn::cast(owner)
                        .and_then(|function| function.body())
                        .map(|body| body.syntax().text_range())
                });
            if let Some(body) = body {
                push(param.pat(), body.start(), body.end());
            }
        } else if let Some(for_loop) = ast::ForExpr::cast(node.clone()) {
            if let Some(body) = ast::HasLoopBody::loop_body(&for_loop) {
                let body = body.syntax().text_range();
                push(for_loop.pat(), body.start(), body.end());
            }
        } else if let Some(arm) = ast::MatchArm::cast(node.clone()) {
            if let Some(pat) = arm.pat() {
                let start = pat.syntax().text_range().end();
                push(Some(pat), start, node.text_range().end());
            }
        } else if let Some(condition) = ast::LetExpr::cast(node.clone()) {
            // The rest of a `&&` chain and the block it guards.
            let end = node.ancestors().find_map(|ancestor| {
                if let Some(branch) = ast::IfExpr::cast(ancestor.clone()) {
                    branch.then_branch().map(|block| block.syntax().clone())
                } else if let Some(looped) = ast::WhileExpr::cast(ancestor.clone()) {
                    ast::HasLoopBody::loop_body(&looped).map(|block| block.syntax().clone())
                } else {
                    ast::MatchArm::cast(ancestor).map(|arm| arm.syntax().clone())
                }
            });
            if let Some(end) = end {
                push(
                    condition.pat(),
                    node.text_range().end(),
                    end.text_range().end(),
                );
            }
        } else if let Some(call) = ast::MacroCall::cast(node.clone())
            && let Some(tree) = call.token_tree()
            && call
                .path()
                .is_none_or(|path| path.syntax().text() != "stringify")
            // Only arguments spelling a binder are worth parsing again.
            && tree
                .syntax()
                .descendants_with_tokens()
                .any(|element| {
                    matches!(
                        element.kind(),
                        SyntaxKind::PIPE
                            | SyntaxKind::FOR_KW
                            | SyntaxKind::MATCH_KW
                            | SyntaxKind::LET_KW
                    )
                })
        {
            macro_arguments.push(tree.syntax().clone());
        }
    }
    for tree in macro_arguments {
        let text = tree.text().to_string();
        let Some(inner) = text.get(1..text.len().saturating_sub(1)) else {
            continue;
        };
        let inner_start = tree.text_range().start() + TextSize::from(1);
        // Arguments of a call (`assert_eq!(a, b)`), or else statements.
        // Syntax of the macro's own reads as neither and records nothing.
        for (prefix, suffix) in [("fn f() { f(", "\n); }"), ("fn f() { ", "\n }")] {
            let Some(parse) = parse_clean_source_file(&format!("{prefix}{inner}{suffix}")) else {
                continue;
            };
            let shift = TextSize::of(prefix);
            let inner_end = shift + TextSize::of(inner);
            let Some(body) = parse
                .tree()
                .syntax()
                .descendants()
                .find_map(ast::Fn::cast)
                .and_then(|wrapper| wrapper.body())
            else {
                continue;
            };
            collect_scoped_pattern_bindings(
                body.syntax(),
                &|offset| to_outer(inner_start + (offset.min(inner_end).max(shift) - shift)),
                found,
            );
            break;
        }
    }
}

/// `line_of` maps a tree offset to a 1-based line, and `fn_line` is the
/// 1-based line of the function's `fn` keyword — the two inputs that make
/// this helper reusable over the file text (the summarizer) and over a
/// standalone function text (re-extraction), each with its own
/// [`LineIndex`].
fn collect_body_shadow_facts(
    function: &ast::Fn,
    line_of: &impl Fn(TextSize) -> usize,
    fn_line: usize,
) -> (Vec<String>, Vec<LetBindingFact>) {
    let mut nested_fn_names: Vec<String> = Vec::new();
    for nested_fn in function.syntax().descendants().filter_map(ast::Fn::cast) {
        // Descendants include the function itself; text ranges uniquely
        // identify nodes within the tree, so this drops exactly the self
        // entry.
        if nested_fn.syntax().text_range() == function.syntax().text_range() {
            continue;
        }
        if let Some(name) = nested_fn.name() {
            nested_fn_names.push(name.text().to_string());
        }
    }
    // #20180: a macro argument is an opaque token tree, so an item written
    // inside it (`assert_eq!({ fn owner() -> i32 { 777 } owner() }, 777)`) is
    // no `Fn` or `Use` node. Read the tokens: `fn <name>` declares a local
    // function there, as a nested `fn` statement does. Over-reading only
    // withholds credit (fail closed). `stringify!` declares nothing.
    let in_token_tree = |token: &ra_ap_syntax::SyntaxToken| {
        let mut inside = false;
        for node in token.parent_ancestors() {
            if node.kind() != ra_ap_syntax::SyntaxKind::TOKEN_TREE {
                continue;
            }
            inside = true;
            // `stringify ! ( .. )`, as a call of its own or nested in
            // another macro's argument, where it is tokens too.
            let mut before = node.first_token().and_then(|first| first.prev_token());
            let mut words = Vec::new();
            while let Some(current) = before {
                if !current.kind().is_trivia() {
                    words.push(current.text().to_string());
                    if words.len() == 2 {
                        break;
                    }
                }
                before = current.prev_token();
            }
            if words == ["!", "stringify"] {
                return false;
            }
        }
        inside
    };
    let next_word = |token: &ra_ap_syntax::SyntaxToken| {
        let mut next = token.next_token();
        while let Some(current) = next {
            if !current.kind().is_trivia() {
                return (current.kind() == ra_ap_syntax::SyntaxKind::IDENT)
                    .then(|| current.text().trim_start_matches("r#").to_string());
            }
            next = current.next_token();
        }
        None
    };
    let previous_word = |token: &ra_ap_syntax::SyntaxToken| {
        let mut previous = token.prev_token();
        while let Some(current) = previous {
            if !current.kind().is_trivia() {
                return (current.kind() == ra_ap_syntax::SyntaxKind::IDENT)
                    .then(|| current.text().trim_start_matches("r#").to_string());
            }
            previous = current.prev_token();
        }
        None
    };
    // `use <path> as <name>;` in a macro argument binds the name to another
    // item throughout the block that holds it, before the `use` as well as
    // after. It is recorded like a `let` of that name on the block's first
    // line, which only a call of that same name consults: an unrelated
    // rename must not count as a nested function for the consumers that
    // refuse on any. It is recorded only when that block calls the name and
    // nothing outside the block does: the entry has no end line, so a call
    // after the block would read as shadowed too. A rename
    // to the path's own last segment (`use demo::owner as owner;`) changes
    // nothing and is left out, like a `use` that does not rename.
    let mut renamed_in_macro: Vec<(TextSize, String)> = Vec::new();
    let mut bare_calls = None;
    for token in function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            matches!(
                token.kind(),
                ra_ap_syntax::SyntaxKind::FN_KW | ra_ap_syntax::SyntaxKind::USE_KW
            )
        })
        .filter(in_token_tree)
    {
        match token.kind() {
            ra_ap_syntax::SyntaxKind::FN_KW => nested_fn_names.extend(next_word(&token)),
            ra_ap_syntax::SyntaxKind::USE_KW => {
                // The block: the nearest braced token tree, or the macro's
                // own argument when the `use` sits in no braces.
                let trees = || {
                    token
                        .parent_ancestors()
                        .filter(|node| node.kind() == ra_ap_syntax::SyntaxKind::TOKEN_TREE)
                };
                let Some(block) = trees()
                    .find(|node| {
                        node.first_token()
                            .is_some_and(|first| first.kind() == ra_ap_syntax::SyntaxKind::L_CURLY)
                    })
                    .or_else(|| trees().next())
                else {
                    continue;
                };
                let range = block.text_range();
                // One `use` statement, which ends at its `;` or with the block.
                let mut aliases: Vec<String> = Vec::new();
                let mut next = token.next_token();
                while let Some(current) = next {
                    if current.kind() == ra_ap_syntax::SyntaxKind::SEMICOLON
                        || !range.contains_range(current.text_range())
                    {
                        break;
                    }
                    if current.kind() == ra_ap_syntax::SyntaxKind::AS_KW
                        && let Some(alias) = next_word(&current)
                        && previous_word(&current).as_deref() != Some(alias.as_str())
                    {
                        aliases.push(alias);
                    }
                    next = current.next_token();
                }
                if aliases.is_empty() {
                    continue;
                }
                let calls =
                    bare_calls.get_or_insert_with(|| bare_call_sites(function, &in_token_tree));
                for alias in aliases {
                    // Every call of the name sits in this block, and one of
                    // them is code (not text under `stringify!`).
                    let mut inside = false;
                    let mut outside = false;
                    for (name, at, code) in calls.iter() {
                        if *name != alias {
                            continue;
                        }
                        if !range.contains_range(*at) {
                            outside = true;
                        } else if *code {
                            inside = true;
                        }
                    }
                    if inside && !outside {
                        renamed_in_macro.push((range.start(), alias));
                    }
                }
            }
            _ => {}
        }
    }
    nested_fn_names.sort();
    nested_fn_names.dedup();

    // #23064: an attribute of the function (`#[case({ let x = ..; x })]`)
    // stands before this and binds nothing in its body.
    let body_anchor = function
        .fn_token()
        .map(|token| token.text_range().start())
        .unwrap_or_else(|| function.syntax().text_range().start());
    let mut let_bindings: Vec<LetBindingFact> = Vec::new();
    for let_stmt in function
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
    {
        if let_stmt.syntax().text_range().start() < body_anchor {
            continue;
        }
        // The initializer-less `;` bound (#3728 round-5): `let flag;` has
        // no initializer, produces no binding fact, and can never shadow.
        if let_stmt.initializer().is_none() {
            continue;
        }
        let Some(pattern) = let_stmt.pat() else {
            continue;
        };
        let stmt_end = let_stmt.syntax().text_range().end();
        let Some(body_relative_line) = line_of(stmt_end).checked_sub(fn_line) else {
            continue;
        };
        let shadow_after_offset = usize::from(stmt_end - body_anchor);
        let shadow_after_offset = u32::try_from(shadow_after_offset).unwrap_or(u32::MAX);
        let mut names = Vec::new();
        push_pattern_binding_names(&pattern, &mut names);
        names.sort();
        names.dedup();
        for name in names {
            let_bindings.push(LetBindingFact {
                line: body_relative_line,
                name,
                shadow_after_offset,
                scope_end: None,
            });
        }
    }
    // A macro argument is an opaque token tree, so a `let` written inside it
    // (`assert!({ let thr = ..; thr(1) })`) is no `LetStmt` node. Read the
    // tokens: an initialized `let <pattern> =` still shadows from its own
    // line. Over-reading a pattern only withholds credit (fail closed).
    for token in function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == ra_ap_syntax::SyntaxKind::LET_KW)
        .filter(|token| token.text_range().start() >= body_anchor)
        .filter(|token| {
            token
                .parent_ancestors()
                .any(|node| node.kind() == ra_ap_syntax::SyntaxKind::TOKEN_TREE)
        })
    {
        let _let_kw_line = line_of(token.text_range().start());
        let mut pattern = String::new();
        let mut in_type = false;
        let mut initialized = false;
        // A `:` ends the pattern only outside brackets: a struct-field
        // pattern (`Foo { a: score }`) carries a `:` inside its braces
        // and must keep binding `score` (fail closed).
        let mut depth = 0usize;
        let mut next = token.next_token();
        while let Some(current) = next {
            let kind = current.kind();
            if depth == 0 && kind == ra_ap_syntax::SyntaxKind::EQ {
                initialized = true;
                break;
            }
            if kind == ra_ap_syntax::SyntaxKind::SEMICOLON {
                break;
            }
            if depth == 0 && kind == ra_ap_syntax::SyntaxKind::COLON {
                in_type = true;
            } else {
                match kind {
                    ra_ap_syntax::SyntaxKind::L_PAREN
                    | ra_ap_syntax::SyntaxKind::L_BRACK
                    | ra_ap_syntax::SyntaxKind::L_CURLY => depth += 1,
                    ra_ap_syntax::SyntaxKind::R_PAREN
                    | ra_ap_syntax::SyntaxKind::R_BRACK
                    | ra_ap_syntax::SyntaxKind::R_CURLY => depth = depth.saturating_sub(1),
                    _ => {}
                }
                if !in_type {
                    pattern.push_str(current.text());
                }
            }
            next = current.next_token();
        }
        if initialized {
            let mut cursor = token.clone();
            let mut stmt_end = token.text_range().end();
            while let Some(next) = cursor.next_token() {
                if next.kind() == ra_ap_syntax::SyntaxKind::SEMICOLON {
                    stmt_end = next.text_range().end();
                    break;
                }
                cursor = next;
            }
            let Some(body_relative_line) = line_of(stmt_end).checked_sub(fn_line) else {
                continue;
            };
            let shadow_after_offset =
                u32::try_from(usize::from(stmt_end - body_anchor)).unwrap_or(u32::MAX);
            for name in let_pattern_binding_names(pattern.trim()) {
                let_bindings.push(LetBindingFact {
                    line: body_relative_line,
                    name,
                    shadow_after_offset,
                    scope_end: None,
                });
            }
        }
    }
    // The rename is recorded only for a name no `let` in the function binds:
    // a rename to the name of a local the assertions read is not a second
    // binding of that local, and must not unsettle the readers that count a
    // local's bindings.
    if !renamed_in_macro.is_empty() {
        let bound: BTreeSet<String> = let_bindings
            .iter()
            .map(|binding| binding.name.clone())
            .collect();
        for (offset, name) in renamed_in_macro {
            if bound.contains(&name) {
                continue;
            }
            if let Some(line) = line_of(offset).checked_sub(fn_line) {
                // No offset: the rename holds from the block's first line on,
                // before its own `;` too, which is the line-only rule.
                let_bindings.push(LetBindingFact {
                    line,
                    name,
                    shadow_after_offset: 0,
                    scope_end: None,
                });
            }
        }
    }
    // #3727: a parameter, `for`, match-arm or `if let` / `while let` pattern
    // rebinds a name inside its own scope. Only a name that scope calls bare
    // can impersonate a callee, so only those are recorded.
    let mut scoped = Vec::new();
    collect_scoped_pattern_bindings(function.syntax(), &|offset| offset, &mut scoped);
    scoped.retain(|(scope, _)| scope.start() >= body_anchor);
    if !scoped.is_empty() {
        let calls = bare_calls.get_or_insert_with(|| bare_call_sites(function, &in_token_tree));
        for (scope, name) in scoped {
            if !calls
                .iter()
                .any(|(called, at, _)| *called == name && scope.contains_range(*at))
            {
                continue;
            }
            let (Some(line), Some(end_line)) = (
                line_of(scope.start()).checked_sub(fn_line),
                line_of(scope.end()).checked_sub(fn_line),
            ) else {
                continue;
            };
            let relative = |offset: TextSize| {
                u32::try_from(usize::from(offset - body_anchor)).unwrap_or(u32::MAX)
            };
            let_bindings.push(LetBindingFact {
                line,
                name,
                shadow_after_offset: relative(scope.start()),
                scope_end: Some(BindingScopeEnd {
                    line: end_line,
                    offset: relative(scope.end()),
                }),
            });
        }
    }
    let_bindings.sort_by(|left, right| left.line.cmp(&right.line).then(left.name.cmp(&right.name)));
    let_bindings.dedup();
    (nested_fn_names, let_bindings)
}

/// Parser-backed shadow facts (#3727 Slice A) for a bare body text that is
/// not necessarily a `fn` item — harness-subject invocation spans and
/// merged evidence bodies. The text is wrapped in a synthetic `fn` item
/// whose braces share the body's first line, so every wrapped fact's
/// body-relative line equals its line relative to the ORIGINAL body text
/// and needs no offset repair. Empty facts when the wrapped text does not
/// parse cleanly: the descent only ever sees real syntax, and the
/// consumers' flag law routes fallback decisions off these fields.
pub(crate) fn shadow_facts_for_body_text(body: &str) -> (Vec<String>, Vec<LetBindingFact>) {
    // The wrapper must be a COMPLETE fn item: an unclosed brace makes
    // `SourceFile::parse` report errors and the fail-closed branch below
    // return empty facts for every body — the exact producer regression
    // the non-empty-facts tests pin (#3739 review). The closing brace sits
    // on its own line after the body, so the opening line — and every
    // body-relative offset — is unchanged.
    let wrapped = format!("fn __ripr_shadow_facts__() {{ {body}\n}}");
    let Some(parse) = parse_clean_source_file(&wrapped) else {
        return (Vec::new(), Vec::new());
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return (Vec::new(), Vec::new());
    };
    let line_index = LineIndex::new(&wrapped);
    // The `fn` keyword sits at offset 0, i.e. line 1 — exactly the base
    // that makes `line - fn_line` body-relative for the original text.
    collect_body_shadow_facts(&function, &|offset| line_index.line(offset), 1)
}

/// The `#[path]` target shapes of `source`'s top-level out-of-line
/// `mod name;` declarations, through the producer the index uses. `None`
/// when the source is not parser-valid.
pub(crate) fn module_path_targets(source: &str) -> Option<Vec<ModulePathTarget>> {
    // #13754: pure in the text; a long-lived server keeps the answer.
    static KEPT: std::sync::LazyLock<
        crate::analysis::process_text_memo::ProcessTextMemo<(), Option<Vec<ModulePathTarget>>>,
    > = std::sync::LazyLock::new(Default::default);
    crate::analysis::process_text_memo::kept_by_text(
        &KEPT,
        source,
        |targets| {
            targets
                .as_ref()
                .map_or(1, |targets| 1 + targets.len() * 128)
        },
        || module_path_targets_uncached(source),
    )
}

fn module_path_targets_uncached(source: &str) -> Option<Vec<ModulePathTarget>> {
    let parse = parse_clean_source_file(source)?;
    let line_index = LineIndex::new(source);
    Some(
        module_declaration_facts(&parse.tree(), &line_index)
            .into_iter()
            .map(|declaration| declaration.path_target)
            .collect(),
    )
}

/// The `#[path]` literals of the `mod name;` items that sit in inline modules
/// (`mod store { #[path = "h.rs"] mod handle; }`), each with those modules,
/// outermost first. rustc resolves the literal below the directory they own.
/// `None` when the source is not parser-valid, a target is not one literal, or
/// an enclosing module moves that directory by a `#[path]` of its own.
pub(crate) fn nested_module_path_literals(source: &str) -> Option<Vec<(Vec<String>, String)>> {
    let parse = parse_clean_source_file(source)?;
    let mut literals = Vec::new();
    for module in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter(|module| module.item_list().is_none())
        .filter(|module| enclosing_inline_modules(module).is_some_and(|inline| !inline.is_empty()))
    {
        let attributes = module
            .attrs()
            .map(|attr| attr.syntax().text().to_string())
            .collect::<Vec<_>>();
        match path_target_from_attributes(&attributes) {
            ModulePathTarget::Default => {}
            ModulePathTarget::Literal(literal) => {
                literals.push((block_inline_modules(&module)?, literal));
            }
            ModulePathTarget::Unknown => return None,
        }
    }
    Some(literals)
}

/// The block-level out-of-line `mod name;` declarations of `source`, through
/// the producer the index uses: an `include!`d fragment that is not an indexed
/// Rust file still pastes them into its including unit (#20044). `None` when
/// the source is not parser-valid.
pub(crate) fn block_module_declarations(source: &str) -> Option<Vec<ModuleDeclarationFact>> {
    let parse = parse_clean_source_file(source)?;
    let line_index = LineIndex::new(source);
    Some(
        module_declaration_facts(&parse.tree(), &line_index)
            .into_iter()
            .filter(|declaration| declaration.block_level)
            .collect(),
    )
}

/// Classifies the `#[path]` attributes of one declaration into the bounded
/// target shape. Exactly one plain string-literal attribute resolves; absence
/// falls back to default name resolution; anything else (multiple `path`
/// attributes, macro-call arguments, concatenated targets) is a typed unknown
/// that fails closed downstream instead of resolving the wrong file.
///
/// A `path` attribute introduced conditionally by `cfg_attr` is also a typed
/// unknown (#3533): which file the compiler loads depends on the active
/// configuration, so neither the introduced target nor the default layout is
/// statically resolvable. Returning `Default` here would resolve the default
/// file that Rust does not compile under the conditional configuration and
/// could hand its functions an evidence role they did not earn.
pub(super) fn path_target_from_attributes(attributes: &[String]) -> ModulePathTarget {
    if cfg_predicates::attributes_conditionally_introduce_path(
        attributes.iter().map(String::as_str),
    ) {
        return ModulePathTarget::Unknown;
    }
    let path_attributes = attributes
        .iter()
        .filter(|attribute| attribute_path_name(attribute).as_deref() == Some("path"))
        .collect::<Vec<_>>();
    match path_attributes.as_slice() {
        [] => ModulePathTarget::Default,
        [attribute] => match attribute_string_literal(attribute) {
            Some(literal) => ModulePathTarget::Literal(literal),
            None => ModulePathTarget::Unknown,
        },
        // Duplicate `#[path]` attributes are ambiguous input.
        [..] => ModulePathTarget::Unknown,
    }
}

/// The literals the top-level `mod name;` declarations of `source` whose
/// `#[path]` target is a typed unknown can load, whatever the configuration
/// (#20309): `["windows.rs", "unix.rs"]` for a module with one `cfg_attr` path
/// per platform. `None` when the source is not parser-valid or one of them
/// names its file in a way that is not a plain string literal.
pub(crate) fn unresolved_module_path_literals(source: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file(source)?;
    let mut literals = Vec::new();
    for module in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter(|module| module.item_list().is_none())
    {
        let attributes = module
            .attrs()
            .map(|attr| attr.syntax().text().to_string())
            .collect::<Vec<_>>();
        if path_target_from_attributes(&attributes) != ModulePathTarget::Unknown {
            continue;
        }
        // Only a declaration directly in the file resolves beside it.
        if module.syntax().parent().map(|parent| parent.kind()) != Some(SyntaxKind::SOURCE_FILE) {
            return None;
        }
        for attribute in &attributes {
            if attribute_path_name(attribute).as_deref() == Some("path") {
                literals.push(attribute_string_literal(attribute)?);
            } else if cfg_predicates::attributes_conditionally_introduce_path([attribute.as_str()])
            {
                literals.extend(cfg_predicates::conditional_path_literals(attribute)?);
            }
        }
    }
    Some(literals)
}

/// Returns the attribute's path name (`path` for `#[path = "..."]` and
/// `#[r#path = "..."]`), using the same whitespace-insensitive normalization
/// as the test-attribute classifier. The raw-identifier prefix is stripped so
/// callers compare the ident rustc uses, not the source spelling.
fn attribute_path_name(attribute: &str) -> Option<String> {
    let body = attribute.trim().strip_prefix("#[")?;
    let body = body.strip_prefix("![").unwrap_or(body);
    let closing = body.rfind(']')?;
    let head = body.get(..closing)?.trim();
    let head = head.split('=').next()?.trim();
    let path = head
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    let path = path.trim_start_matches("::");
    let path = cfg_predicates::rust_ident_name(path);
    (!path.is_empty()).then_some(path.to_string())
}

/// Returns the string-literal argument of `#[path = "<literal>"]`, decoding
/// plain and raw string spellings. `None` for any other shape.
fn attribute_string_literal(attribute: &str) -> Option<String> {
    let body = attribute.trim().strip_prefix("#[")?;
    let closing = body.rfind(']')?;
    let head = body.get(..closing)?;
    let (_, value) = head.split_once('=')?;
    parse_rust_string_literal(value.trim())
}

/// Symbol id the Rust parser assigns `function` in `path`, matching `ripr check`
/// owner minting (#20369).
pub(crate) fn rust_symbol_id_for_function(path: &Path, function: &ast::Fn) -> Option<SymbolId> {
    let name = function.name()?;
    Some(parser_symbol_id(
        path,
        function,
        unraw_identifier(name.text()),
    ))
}

fn parser_symbol_id(path: &Path, function: &ast::Fn, name: &str) -> SymbolId {
    // The stable text projection keeps distinct raw-byte paths distinct
    // in owner identity; lossy rendering would merge same-named
    // functions across invalid-byte filenames (#3609).
    let mut segments = vec![crate::analysis::stable_path_text(path)];

    let mut modules = function
        .syntax()
        .ancestors()
        .skip(1)
        .filter_map(ast::Module::cast)
        .filter_map(|module| {
            module
                .name()
                .map(|module_name| module_name.text().to_string())
        })
        .collect::<Vec<_>>();
    modules.reverse();
    segments.extend(modules);

    if let Some(impl_block) = function
        .syntax()
        .ancestors()
        .skip(1)
        .find_map(ast::Impl::cast)
    {
        segments.push(impl_owner_segment(&impl_block));
    }

    segments.push(name.to_string());
    SymbolId(segments.join("::"))
}

/// Where `function` is declared (#4478): the nearest enclosing item that
/// decides which call syntax can name it. The walk stops at the first `fn`,
/// `impl` or `trait` ancestor, so a helper `fn` nested in a method body is
/// `Local`, not a method of the `impl`.
fn function_item_fact(function: &ast::Fn) -> FunctionItemFact {
    let container = function
        .syntax()
        .ancestors()
        .skip(1)
        .find_map(|node| {
            if ast::Fn::can_cast(node.kind()) {
                return Some(FunctionContainer::Local);
            }
            if let Some(impl_block) = ast::Impl::cast(node.clone()) {
                let self_ty = impl_block
                    .self_ty()
                    .map(|ty| compact_syntax_text(ty.syntax().text().to_string()));
                return Some(match (impl_block.trait_(), self_ty) {
                    (_, None) => FunctionContainer::Unknown,
                    (None, Some(self_ty)) => FunctionContainer::Inherent { self_ty },
                    (Some(trait_ty), Some(self_ty)) => FunctionContainer::TraitImpl {
                        trait_path: compact_syntax_text(trait_ty.syntax().text().to_string()),
                        self_ty,
                        impl_generics: impl_block
                            .generic_param_list()
                            .map(|list| compact_syntax_text(list.syntax().text().to_string())),
                    },
                });
            }
            let trait_item = ast::Trait::cast(node)?;
            Some(match trait_item.name() {
                Some(name) => FunctionContainer::Trait {
                    trait_name: name.text().to_string(),
                },
                None => FunctionContainer::Unknown,
            })
        })
        .unwrap_or(FunctionContainer::Free);
    let has_self_param = function
        .param_list()
        .is_some_and(|params| params.self_param().is_some());
    FunctionItemFact {
        container,
        has_self_param,
        has_body: function.body().is_some(),
    }
}

/// The item a type-path call `T::name(` would find this `fn` in (#4558).
/// The nearest enclosing `fn`, `impl` or `trait` decides; modules and the
/// file root make it a free function.
fn function_impl_context(function: &ast::Fn) -> FunctionImplContext {
    for ancestor in function.syntax().ancestors().skip(1) {
        if ast::Fn::can_cast(ancestor.kind())
            || ast::BlockExpr::can_cast(ancestor.kind())
            || ast::Const::can_cast(ancestor.kind())
            || ast::Static::can_cast(ancestor.kind())
        {
            // A `fn` item local to a function, block, const or static
            // initializer is not nameable through a type.
            return FunctionImplContext::Free;
        }
        if ast::Trait::can_cast(ancestor.kind()) {
            return FunctionImplContext::Unknown;
        }
        if let Some(impl_block) = ast::Impl::cast(ancestor) {
            return impl_self_type_name(&impl_block)
                .map_or(FunctionImplContext::Unknown, |self_type| {
                    FunctionImplContext::Impl { self_type }
                });
        }
    }
    FunctionImplContext::Free
}

/// Last segment of an impl's self type when it is a plain named path that
/// is not one of the impl's own generic parameters (`impl<T> Trait for T`
/// reaches every type).
fn impl_self_type_name(impl_block: &ast::Impl) -> Option<String> {
    let ast::Type::PathType(path_type) = impl_block.self_ty()? else {
        return None;
    };
    let segment = path_type.path()?.segment()?;
    let name = segment.name_ref()?.text().to_string();
    let is_generic_parameter = impl_block.generic_param_list().is_some_and(|params| {
        params.type_or_const_params().any(|param| {
            param
                .syntax()
                .children()
                .filter_map(ast::Name::cast)
                .any(|param_name| param_name.text() == name.as_str())
        })
    });
    (!is_generic_parameter).then_some(name)
}

fn impl_owner_segment(impl_block: &ast::Impl) -> String {
    let self_ty = match impl_block.self_ty() {
        Some(ty) => compact_syntax_text(ty.syntax().text().to_string()),
        None => "unknown".to_string(),
    };
    match impl_block.trait_() {
        Some(trait_ty) => format!(
            "impl {} for {self_ty}",
            compact_syntax_text(trait_ty.syntax().text().to_string())
        ),
        None => format!("impl {self_ty}"),
    }
}

fn compact_syntax_text(text: String) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Same-named owners in one file (cfg-gated twins) get a 1-based `#<n>`
/// suffix in source order. The ordinal, unlike a line number, does not move
/// when an edit lands above the twins, so their seams and canonical gap ids
/// stay put (#18075). Readers treat a suffixed owner as one that cannot
/// establish identity on its own (`duplicate_owner_base` in the outcome output).
fn disambiguate_duplicate_symbol_ids(functions: &mut [FunctionFact]) {
    let mut by_id = BTreeMap::<String, Vec<(usize, usize)>>::new();
    for (index, function) in functions.iter().enumerate() {
        by_id
            .entry(function.id.0.clone())
            .or_default()
            .push((function.start_line, index));
    }
    for mut twins in by_id.into_values().filter(|twins| twins.len() > 1) {
        twins.sort_unstable();
        for (ordinal, (_, index)) in twins.into_iter().enumerate() {
            if let Some(function) = functions.get_mut(index) {
                function.id.0 = format!("{}#{}", function.id.0, ordinal + 1);
            }
        }
    }
}

/// Whether a function carries a test-framework attribute (`#[test]`,
/// `#[tokio::test]`, `#[async_std::test]`, `#[actix_rt::test]`,
/// `#[actix_web::test]`, `#[test_log::test]`, `#[rstest]`). Parser-backed, so
/// commented-out or string-embedded lookalikes never count.
pub(crate) fn has_test_attribute(function: &ast::Fn) -> bool {
    function.attrs().any(|attr| {
        if cfg_predicates::attribute_introduces_only_test(&attr.syntax().text().to_string()) {
            return true;
        }
        if let Some(path) = attribute_harness_path(&attr)
            && (names_exact_harness_path(&path, "test")
                || names_exact_harness_path(&path, "tokio::test")
                || names_exact_harness_path(&path, "async_std::test")
                || names_exact_harness_path(&path, "actix_rt::test")
                || names_exact_harness_path(&path, "actix_web::test")
                || names_exact_harness_path(&path, "test_log::test"))
        {
            return true;
        }
        let compact = attr
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>();
        compact == "#[rstest]" || compact.starts_with("#[rstest(")
    })
}

fn attribute_harness_path(attr: &ast::Attr) -> Option<String> {
    attr.path().map(|path| {
        path.syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
    })
}

fn names_exact_harness_path(path: &str, harness: &str) -> bool {
    path.strip_prefix("::").unwrap_or(path) == harness
}

/// Returns whether a function is nested in a module gated by a test-only cfg.
///
/// The cfg-term semantics live in one shared authority
/// (`facts::cfg_predicates`, #3530) so the parser producer and the facts
/// normalizer cannot drift: nested `all(test, ...)` conjunctions, whitespace
/// and multi-line spellings, and bounded `cfg_attr` forms classify
/// identically on both sides.
fn is_cfg_test_module_member(function: &ast::Fn) -> bool {
    function
        .syntax()
        .ancestors()
        .filter_map(ast::Module::cast)
        .any(|module| module_attributes_require_test(&module))
}

/// One parser-backed inline or out-of-line module whose attributes structurally
/// require a test build. Nested modules inside an already test-gated module
/// are omitted so they cannot compete as insertion anchors.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct GovernedCfgTestModule {
    pub(crate) name: String,
    pub(crate) parent_modules: Vec<String>,
    pub(crate) item_start: usize,
    pub(crate) body_start: Option<usize>,
    pub(crate) close_brace_start: Option<usize>,
    pub(crate) is_inline: bool,
    /// Every outer and inner attribute on the module is known to be enabled
    /// in a plain `cargo test` build. `false` covers feature, target and
    /// other gates whose state ripr does not assume.
    pub(crate) enabled_in_test_build: bool,
}

/// Parser-owned inventory of governed `cfg(test)` modules in one source file.
///
/// Uses the same `cfg_predicates` authority as cfg-test membership. `None`
/// means the file was not parser-valid; callers stay Missing rather than
/// guessing from line text.
pub(crate) fn governed_cfg_test_modules(source: &str) -> Option<Vec<GovernedCfgTestModule>> {
    let parse = parse_clean_source_file(source)?;
    Some(governed_cfg_test_modules_in(&parse.tree()))
}

/// Module facts new-test-target admission reads from one source file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct InlineUnitModuleLayout {
    /// [`governed_cfg_test_modules`] for the file.
    pub(crate) modules: Vec<GovernedCfgTestModule>,
    /// Every function's enclosing non-cfg-test module names, keyed by start
    /// line, as [`production_owner_module_path`] answers one line at a time.
    pub(crate) owner_module_paths: BTreeMap<usize, Vec<String>>,
}

/// [`InlineUnitModuleLayout`] from one parse of `source`. `None` when the
/// file is not parser-valid.
pub(crate) fn inline_unit_module_layout(source: &str) -> Option<InlineUnitModuleLayout> {
    let parse = parse_clean_source_file(source)?;
    let file = parse.tree();
    Some(InlineUnitModuleLayout {
        modules: governed_cfg_test_modules_in(&file),
        owner_module_paths: production_owner_module_paths_in(&file, &LineIndex::new(source)),
    })
}

fn governed_cfg_test_modules_in(file: &ast::SourceFile) -> Vec<GovernedCfgTestModule> {
    let mut modules = Vec::new();
    for module in file.syntax().descendants().filter_map(ast::Module::cast) {
        if module
            .syntax()
            .ancestors()
            .skip(1)
            .any(|node| ast::Fn::can_cast(node.kind()))
        {
            continue;
        }
        if !module_attributes_require_test(&module) {
            continue;
        }
        if ancestor_module_requires_test(&module) {
            continue;
        }
        let Some(name) = module.name() else {
            continue;
        };
        let parent_modules = ancestor_module_names(&module);
        let item_start = usize::from(module.syntax().text_range().start());
        let enabled_in_test_build = module
            .attrs()
            .chain(
                module
                    .item_list()
                    .into_iter()
                    .flat_map(|items| items.attrs()),
            )
            .all(|attr| {
                cfg_predicates::attribute_test_build_availability(&attr.syntax().text().to_string())
                    == Some(true)
            });
        match module.item_list() {
            Some(items) => {
                let Some(open) = items.l_curly_token() else {
                    continue;
                };
                let Some(close) = items.r_curly_token() else {
                    continue;
                };
                modules.push(GovernedCfgTestModule {
                    name: name.text().to_string(),
                    parent_modules,
                    item_start,
                    body_start: Some(usize::from(open.text_range().end())),
                    close_brace_start: Some(usize::from(close.text_range().start())),
                    is_inline: true,
                    enabled_in_test_build,
                });
            }
            None => modules.push(GovernedCfgTestModule {
                name: name.text().to_string(),
                parent_modules,
                item_start,
                body_start: None,
                close_brace_start: None,
                is_inline: false,
                enabled_in_test_build,
            }),
        }
    }
    modules.sort_by(|left, right| {
        left.parent_modules
            .cmp(&right.parent_modules)
            .then(left.name.cmp(&right.name))
            .then(left.item_start.cmp(&right.item_start))
    });
    modules
}

/// Enclosing module names of the production function on `start_line`, excluding
/// cfg-test modules. `None` when the file does not parse or the function is
/// missing.
#[cfg(test)]
pub(crate) fn production_owner_module_path(source: &str, start_line: usize) -> Option<Vec<String>> {
    let parse = parse_clean_source_file(source)?;
    production_owner_module_paths_in(&parse.tree(), &LineIndex::new(source)).remove(&start_line)
}

/// Enclosing non-cfg-test module names of every function, keyed by start
/// line. When two functions start on one line, the first in source order
/// wins, matching a preorder search for that line.
fn production_owner_module_paths_in(
    file: &ast::SourceFile,
    line_index: &LineIndex,
) -> BTreeMap<usize, Vec<String>> {
    let mut paths = BTreeMap::new();
    for function in file.syntax().descendants().filter_map(ast::Fn::cast) {
        let line = function
            .fn_token()
            .map(|token| line_index.line(token.text_range().start()))
            .unwrap_or_else(|| line_index.line(function.syntax().text_range().start()));
        paths.entry(line).or_insert_with(|| {
            let mut modules = Vec::new();
            for module in function
                .syntax()
                .ancestors()
                .skip(1)
                .filter_map(ast::Module::cast)
            {
                if module_attributes_require_test(&module) {
                    continue;
                }
                if let Some(name) = module.name() {
                    modules.push(name.text().to_string());
                }
            }
            modules.reverse();
            modules
        });
    }
    paths
}

pub(in crate::analysis) fn module_attributes_require_test(module: &ast::Module) -> bool {
    cfg_predicates::attributes_require_test(
        module.attrs().map(|attr| attr.syntax().text().to_string()),
    )
}

fn ancestor_module_requires_test(module: &ast::Module) -> bool {
    module
        .syntax()
        .ancestors()
        .skip(1)
        .filter_map(ast::Module::cast)
        .any(|ancestor| module_attributes_require_test(&ancestor))
}

fn ancestor_module_names(module: &ast::Module) -> Vec<String> {
    let mut names = module
        .syntax()
        .ancestors()
        .skip(1)
        .filter_map(ast::Module::cast)
        .filter_map(|ancestor| ancestor.name().map(|name| name.text().to_string()))
        .collect::<Vec<_>>();
    names.reverse();
    names
}

fn collect_attr_syntax(function: &ast::Fn) -> Vec<String> {
    function
        .attrs()
        .map(|attr| attr.syntax().text().to_string())
        .collect()
}

/// Attributes on the `impl` block directly enclosing `function`, empty for a
/// free function or a trait body.
fn collect_impl_attr_syntax(function: &ast::Fn) -> Vec<String> {
    function
        .syntax()
        .parent()
        .and_then(|list| list.parent())
        .and_then(ast::Impl::cast)
        .map(|item| {
            item.attrs()
                .map(|attr| attr.syntax().text().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `node` sits under a closure, nested `fn`, or `async` block of
/// `body`. Those constructs have their own return target; the owner `fn`
/// itself is outside `body`, so its returns and direct calls stay.
fn enclosed_by_nested_fn_like(node: &ra_ap_syntax::SyntaxNode, body: &ast::BlockExpr) -> bool {
    node.ancestors()
        .take_while(|ancestor| ancestor != body.syntax())
        .any(|ancestor| {
            ast::ClosureExpr::can_cast(ancestor.kind())
                || ast::Fn::can_cast(ancestor.kind())
                || ast::BlockExpr::cast(ancestor).is_some_and(|block| block.async_token().is_some())
        })
}

/// Label of an `unsafe` block that contains an unchecked-assumption call.
pub(crate) const UNCHECKED_ASSUMPTION_LABEL: &str = "unsafe block (unchecked assumption)";

/// Whether the block itself calls the `core::hint` intrinsics
/// `unreachable_unchecked` or `assert_unchecked` (or the `intrinsics` module's
/// spelling). The call path is resolved through the `use` bindings visible at
/// the block (#12196): `std::hint::..` / `core::hint::..` spelled out, a
/// `hint` module or a leaf imported by `use` (renamed or not), or a
/// `use std::hint::*` glob. A bare name that nothing imports, a name a local
/// item defines, or a path under another module (`local::assert_unchecked`)
/// is not established as the intrinsic and keeps the plain `unsafe block`
/// label. A call inside a nested `fn`, closure or `async` block does not run
/// with the block. Parsed calls only: a string, comment or identifier that
/// merely contains the name does not match.
fn block_calls_unchecked_assumption(block: &ast::BlockExpr) -> bool {
    block
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| !enclosed_by_nested_fn_like(call.syntax(), block))
        .filter_map(|call| match call.expr()? {
            ast::Expr::PathExpr(path) => path.path(),
            _ => None,
        })
        .any(|path| call_path_is_unchecked_intrinsic(&path, block))
}

fn call_path_is_unchecked_intrinsic(path: &ast::Path, block: &ast::BlockExpr) -> bool {
    // `::std::hint::..` names the crate root directly: no scope can rebind it.
    if path
        .segments()
        .next()
        .is_some_and(|segment| segment.coloncolon_token().is_some())
    {
        let segments: Option<Vec<String>> = path
            .segments()
            .map(|segment| segment.name_ref().map(|name| name.text().to_string()))
            .collect();
        return segments.is_some_and(|segments| resolves_to_unchecked_intrinsic(&segments, &[]));
    }
    let Some(segments) = path_segments(path) else {
        return false;
    };
    // A parameter, `let` or closure parameter of that name is called instead
    // of an imported function. Fail closed on any such pattern in the function.
    if let [name] = segments.as_slice()
        && binds_local_pattern(block, name)
    {
        return false;
    }
    // Scopes start at the call so a `use` or item in the block itself or in a
    // nested block is seen, innermost first.
    let scopes = scopes_visible_at(path.syntax());
    resolves_to_unchecked_intrinsic(&segments, &scopes)
}

/// Whether any pattern in the function around `block` (or in the block's file
/// when it sits outside a function) binds `name`.
fn binds_local_pattern(block: &ast::BlockExpr, name: &str) -> bool {
    let scope = block
        .syntax()
        .ancestors()
        .find(|ancestor| ast::Fn::can_cast(ancestor.kind()))
        .unwrap_or_else(|| block.syntax().clone());
    scope
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .any(|pattern| {
            // `name` is a plain path segment; a raw-spelled binding
            // (`r#name`) is the same name.
            pattern.name().is_some_and(|bound| {
                let bound = bound.text();
                bound.strip_prefix("r#").unwrap_or(bound) == name
            })
        })
}

/// The item scopes around `node`, innermost first: enclosing statement lists
/// up to the nearest module (inline `mod` or the file). A parent module's
/// imports are not inherited by a child module, so the walk stops there.
fn scopes_visible_at(node: &SyntaxNode) -> Vec<NameScope> {
    let mut scopes = Vec::new();
    for ancestor in node.ancestors() {
        let (items, module_level): (Vec<ast::Item>, bool) =
            if let Some(file) = ast::SourceFile::cast(ancestor.clone()) {
                (file.items().collect(), true)
            } else if let Some(list) = ast::ItemList::cast(ancestor.clone()) {
                (list.items().collect(), true)
            } else if let Some(list) = ast::StmtList::cast(ancestor) {
                let items = list
                    .statements()
                    .filter_map(|stmt| match stmt {
                        ast::Stmt::Item(item) => Some(item),
                        _ => None,
                    })
                    .collect();
                (items, false)
            } else {
                continue;
            };
        scopes.push(name_scope_for_items(&items));
        if module_level {
            break;
        }
    }
    scopes
}

fn resolves_to_unchecked_intrinsic(segments: &[String], scopes: &[NameScope]) -> bool {
    let Some(first) = segments.first() else {
        return false;
    };
    let mut full: Vec<String> = Vec::new();
    let mut settled = false;
    for scope in scopes {
        if let Some(binding) = scope.imports_of(first).next() {
            match binding {
                UseBinding::Path(path) | UseBinding::Renamed(path) => full.extend(path.clone()),
                UseBinding::Opaque => return false,
            }
            full.extend(segments[1..].iter().cloned());
            settled = true;
            break;
        }
        // A local item of that name shadows the standard-library one.
        if scope.defines.contains(first) || scope.child_modules.contains(first) {
            return false;
        }
        // `use std::hint::*;` brings the bare intrinsic names into scope.
        if segments.len() == 1
            && scope
                .globs
                .iter()
                .flatten()
                .any(|prefix| is_std_hint_module(prefix))
        {
            full = ["core", "hint"]
                .iter()
                .map(|segment| segment.to_string())
                .chain(segments.iter().cloned())
                .collect();
            settled = true;
            break;
        }
    }
    if !settled {
        // `std` / `core` are always in scope as crate roots.
        full = segments.to_vec();
    }
    matches!(
        full.as_slice(),
        [root, module, name]
            if matches!(root.as_str(), "std" | "core")
                && matches!(module.as_str(), "hint" | "intrinsics")
                && matches!(name.as_str(), "unreachable_unchecked" | "assert_unchecked")
    )
}

fn is_std_hint_module(prefix: &[String]) -> bool {
    matches!(prefix, [root, module] if matches!(root.as_str(), "std" | "core") && module == "hint")
}

fn push_unsafe_boundary_probe_shapes(
    shapes: &mut Vec<ProbeShapeFact>,
    function: &ast::Fn,
    source: &Arc<str>,
    line_index: &LineIndex,
) {
    if let Some(unsafe_token) = function.unsafe_token() {
        let name = function
            .name()
            .map(|name| name.text().to_string())
            .unwrap_or_else(|| "<anonymous>".to_string());
        push_probe_shape_with_text(
            shapes,
            line_index,
            ProbeShapeKind::UnsafeBoundary,
            unsafe_token.text_range().start(),
            function.syntax().text_range().end(),
            link_shape_text(
                source,
                unsafe_token.text_range().start(),
                format!("unsafe fn {name}"),
            ),
            None,
        );
    }

    for block in function
        .syntax()
        .descendants()
        .filter_map(ast::BlockExpr::cast)
    {
        let Some(unsafe_token) = block.unsafe_token() else {
            continue;
        };
        // #11549: a block that states an unchecked assumption to the compiler
        // (`unreachable_unchecked()`, `assert_unchecked(..)`) makes the
        // surrounding code's soundness depend on it; name that in the label.
        let label = if block_calls_unchecked_assumption(&block) {
            UNCHECKED_ASSUMPTION_LABEL
        } else {
            "unsafe block"
        };
        push_probe_shape_with_text(
            shapes,
            line_index,
            ProbeShapeKind::UnsafeBoundary,
            unsafe_token.text_range().start(),
            block.syntax().text_range().end(),
            link_shape_text(source, unsafe_token.text_range().start(), label.to_string()),
            None,
        );
    }
}

/// RIPR-SPEC-0228: the field path after `self` written by an assignment or
/// compound assignment (`count` for `self.count += 1`, `child.count` for
/// `self.child.count = 0`). Any other place (a local, `*p`, an index, a
/// field of a call result or of another binding) gives `None`, and so does
/// an assignment that spans lines (a changed continuation line would carry
/// only part of it) or whose right-hand side contains, at any depth, a call,
/// method call, macro, closure, `?` or `.await`, or a choice between values
/// (`if`, `match`, a comparison or `&&`/`||`): those keep their
/// `call_deletion`, predicate and other probes (RIPR-SPEC-0228 Non-Goals).
pub(crate) fn field_assignment_path(bin_expr: &ast::BinExpr) -> Option<String> {
    let op = bin_expr.op_token()?;
    if !matches!(
        op.text(),
        "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
    ) {
        return None;
    }
    let rhs = bin_expr.rhs()?;
    let keeps_other_probe = rhs.syntax().descendants().any(|node| {
        matches!(
            ast::Expr::cast(node.clone()),
            Some(
                ast::Expr::CallExpr(_)
                    | ast::Expr::MethodCallExpr(_)
                    | ast::Expr::MacroExpr(_)
                    | ast::Expr::TryExpr(_)
                    | ast::Expr::AwaitExpr(_)
                    | ast::Expr::IfExpr(_)
                    | ast::Expr::MatchExpr(_)
                    | ast::Expr::ClosureExpr(_)
                    // A block or loop can leave the owner before the write
                    // (`self.n = { let Some(n) = x else { return }; n };`).
                    | ast::Expr::BlockExpr(_)
                    | ast::Expr::ReturnExpr(_)
                    | ast::Expr::BreakExpr(_)
                    | ast::Expr::ContinueExpr(_)
                    | ast::Expr::LetExpr(_)
                    | ast::Expr::LoopExpr(_)
                    | ast::Expr::WhileExpr(_)
                    | ast::Expr::ForExpr(_)
            )
        ) || ast::BinExpr::cast(node).is_some_and(|inner| {
            inner
                .op_kind()
                .is_some_and(|op| matches!(op, ast::BinaryOp::CmpOp(_) | ast::BinaryOp::LogicOp(_)))
        })
    });
    // A comment inside the assignment hides it from the textual
    // `field_assignment_target` reader, which the evidence guard and the
    // seam skip rely on, so such writes keep no probe.
    let has_comment = bin_expr
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == ra_ap_syntax::SyntaxKind::COMMENT);
    if bin_expr.syntax().text().contains_char('\n') || keeps_other_probe || has_comment {
        return None;
    }
    let mut place = bin_expr.lhs()?;
    let mut segments = Vec::new();
    loop {
        match place {
            ast::Expr::FieldExpr(field) => {
                // Only plain ASCII names (no `self.0`, `self.r#type` or
                // non-ASCII names), matching `field_assignment_target`.
                let name = field.name_ref()?.text().to_string();
                let plain = name
                    .chars()
                    .next()
                    .is_some_and(|ch| ch == '_' || ch.is_alphabetic())
                    && name
                        .chars()
                        .all(|ch| ch == '_' || crate::analysis::is_name_letter(ch));
                if !plain {
                    return None;
                }
                segments.push(name);
                place = field.expr()?;
            }
            ast::Expr::PathExpr(path) => {
                let path = path.path()?;
                let is_self = path.qualifier().is_none()
                    && path
                        .segment()
                        .is_some_and(|segment| segment.self_token().is_some());
                if !is_self || segments.is_empty() {
                    return None;
                }
                segments.reverse();
                return Some(segments.join("."));
            }
            _ => return None,
        }
    }
}

fn push_probe_shape(
    shapes: &mut Vec<ProbeShapeFact>,
    line_index: &LineIndex,
    text: &str,
    source: &Arc<str>,
    kind: ProbeShapeKind,
    start: TextSize,
    end: TextSize,
) {
    let raw = slice_text(text, start, end);
    let snippet = raw.trim().trim_end_matches(';').to_string();
    if snippet.is_empty() {
        return;
    }
    // Trimming only strips edges, so the snippet still sits verbatim at the
    // leading-trimmed offset; trailing whitespace and `;` fall outside the
    // shared window. `shared_or_owned` re-validates and keeps an owned copy
    // if the span ever disagrees.
    let leading = raw.len() - raw.trim_start().len();
    let link_start = (u32::from(start) as usize).saturating_add(leading);
    let text = SourceText::shared_or_owned(source, link_start, &snippet);
    push_probe_shape_with_text(shapes, line_index, kind, start, end, text, None);
}

/// Drop probe shapes that sit strictly inside a plain `#[test]` function body
/// and inside no other function (#13703). Tests are the instrument, not the
/// surface under test: diff probes treat those lines as test evidence, and
/// repo probes, seam inventory and constant readers skip evidence-role
/// owners, so the shapes only cost memory and cache bytes.
///
/// The rule stays narrow so the parser-time decision cannot disagree with
/// the roles consumers read after test-style normalization:
/// - only a bare `#[test]` attribute qualifies (argument-bearing harness
///   attributes are re-read by normalization and may resolve differently);
/// - a shape on the test's opening line stays (shared-line rule, #9076);
/// - a shape inside any other function, such as a nested helper (#9177),
///   stays whatever that function's role;
/// - `error_path` shapes always stay, because error-path twin pairing reads
///   them across the whole file by byte order.
fn retain_probe_shapes_outside_test_bodies(
    shapes: &mut Vec<ProbeShapeFact>,
    functions: &[FunctionFact],
) {
    let is_plain_test = |function: &&FunctionFact| {
        function.source_role == FunctionSourceRole::TestAttribute
            && function.attrs.iter().any(|attr| {
                attr.chars()
                    .filter(|ch| !ch.is_whitespace())
                    .eq("#[test]".chars())
            })
    };
    let test_bodies: Vec<(usize, usize)> = functions
        .iter()
        .filter(is_plain_test)
        .map(|function| (function.start_line, function.end_line))
        .collect();
    if test_bodies.is_empty() {
        return;
    }
    let other_functions: Vec<(usize, usize)> = functions
        .iter()
        .filter(|function| !is_plain_test(function))
        .map(|function| (function.start_line, function.end_line))
        .collect();
    shapes.retain(|shape| {
        if shape.kind == ProbeShapeKind::ErrorPath {
            return true;
        }
        let (start, end) = (shape.start_line(), shape.end_line());
        let inside_test_body = test_bodies
            .iter()
            .any(|&(fn_start, fn_end)| fn_start < start && end <= fn_end);
        !inside_test_body
            || other_functions
                .iter()
                .any(|&(fn_start, fn_end)| fn_start <= start && end <= fn_end)
    });
}

fn push_probe_shape_with_text(
    shapes: &mut Vec<ProbeShapeFact>,
    line_index: &LineIndex,
    kind: ProbeShapeKind,
    start: TextSize,
    end: TextSize,
    text: SourceText,
    source_lines: Option<(usize, usize)>,
) {
    if text.is_empty() {
        return;
    }
    shapes.push(ProbeShapeFact {
        start_line: probe_shape_position(line_index.line(start)),
        end_line: probe_shape_position(line_index.line_for_range_end(end)),
        start_byte: u32::from(start),
        end_byte: u32::from(end),
        kind,
        text,
        value_consumed: false,
        source_lines: source_lines
            .map(|(first, last)| (probe_shape_position(first), probe_shape_position(last))),
    });
}

/// Link a synthetic or normalized snippet that may not sit verbatim in the
/// source. Verbatim snippets share the allocation; anything else (match-arm
/// normalization, `unsafe fn {name}` synthesis) stays owned with identical
/// text.
fn link_shape_text(source: &Arc<str>, start: TextSize, snippet: String) -> SourceText {
    SourceText::shared_or_owned(source, u32::from(start) as usize, &snippet)
}

fn match_expr_probe_text(
    text: &str,
    scrutinee_range: Option<ra_ap_syntax::TextRange>,
    fallback_range: ra_ap_syntax::TextRange,
) -> String {
    if let Some(range) = scrutinee_range {
        let scrutinee = normalize_probe_shape_text(&slice_text(text, range.start(), range.end()));
        if !scrutinee.is_empty() {
            return format!("match {scrutinee}");
        }
    }

    let raw = slice_text(text, fallback_range.start(), fallback_range.end());
    let snippet = raw.trim();
    let head = snippet
        .split_once('{')
        .map(|(head, _)| head)
        .unwrap_or(snippet);
    normalize_probe_shape_text(head)
}

fn match_arm_probe_text(text: &str, start: TextSize, arrow_start: TextSize) -> String {
    let raw = slice_text(text, start, arrow_start);
    let pattern = raw.trim();
    let head = format!("{pattern} =>");
    normalize_probe_shape_text(&head)
}

/// Complete source ranges of actual match arms, keyed by their existing
/// `=>` token identity. Geometry is independent of probe anchors and text.
/// The range starts at the pattern and includes a trailing arm comma.
/// Invalid/over-budget source and macro token-tree arrows supply no range.
pub(crate) fn match_arm_source_ranges(text: &str) -> BTreeMap<usize, (usize, usize)> {
    let Some(parse) = parse_clean_source_file(text) else {
        return BTreeMap::new();
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::MatchArm::cast)
        .filter_map(|arm| {
            let arrow = arm.fat_arrow_token()?;
            let pattern = arm.pat()?;
            arm.expr()?;
            Some((
                usize::from(arrow.text_range().start()),
                (
                    usize::from(pattern.syntax().text_range().start()),
                    usize::from(arm.syntax().text_range().end()),
                ),
            ))
        })
        .collect()
}

fn normalize_probe_shape_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_predicate_operator(operator: &str) -> bool {
    matches!(
        operator,
        "==" | "!=" | "<=" | ">=" | "<" | ">" | "&&" | "||"
    )
}

fn has_return_value_text(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("Ok(")
        || trimmed.starts_with("Some(")
        || trimmed.contains(" Ok(")
        || trimmed.contains(" Some(")
        || trimmed.contains("None")
}

fn push_call_deletion_probe_shape(
    shapes: &mut Vec<ProbeShapeFact>,
    line_index: &LineIndex,
    text: &str,
    source: &Arc<str>,
    call: &ra_ap_syntax::SyntaxNode,
) {
    let range = call.text_range();
    let before = shapes.len();
    push_probe_shape(
        shapes,
        line_index,
        text,
        source,
        ProbeShapeKind::CallDeletion,
        range.start(),
        range.end(),
    );
    if shapes.len() > before
        && let Some(shape) = shapes.last_mut()
    {
        shape.value_consumed = call_value_is_consumed(call);
    }
}

/// Whether a call's value feeds a consumer: a condition or scrutinee, a
/// named binding, an operand, an argument, a receiver, a field or index
/// base, an element, or the function's non-unit return (through block
/// tails, `if` branches, match arms and `break` out of a `loop` or labeled
/// block). Deleting such a call does not
/// compile, so no mutant answers the repo-scope `call_presence` question;
/// the consumer's own seam carries the behavior (#6677). Any other
/// position, including a statement, `let _ =`, `_ =`, a `_`-prefixed
/// binding, a closure or async block body and a `return` from a unit
/// function (including a same-module `type X = ();` alias, #7101), reads
/// as unconsumed so the `call_presence` seam is kept.
fn call_value_is_consumed(call: &ra_ap_syntax::SyntaxNode) -> bool {
    use ra_ap_syntax::SyntaxKind as K;
    let mut node = call.clone();
    while let Some(parent) = node.parent() {
        match parent.kind() {
            K::PAREN_EXPR
            | K::TRY_EXPR
            | K::AWAIT_EXPR
            | K::REF_EXPR
            | K::CAST_EXPR
            | K::MATCH_ARM_LIST => {}
            // An async block's tail is the future's output, not the
            // enclosing function's value; read it as unconsumed like a
            // closure body.
            K::BLOCK_EXPR => {
                if ast::BlockExpr::cast(parent.clone())
                    .is_some_and(|block| block.async_token().is_some())
                {
                    return false;
                }
            }
            K::STMT_LIST => {
                let is_tail = ast::StmtList::cast(parent.clone())
                    .and_then(|list| list.tail_expr())
                    .is_some_and(|tail| tail.syntax() == &node);
                if !is_tail {
                    return false;
                }
            }
            K::FN => return fn_returns_value(&parent),
            // `break f()` supplies the value of its `loop` or labeled block,
            // so that expression's own position decides.
            K::BREAK_EXPR => match break_value_target(&parent) {
                Some(target) => {
                    node = target;
                    continue;
                }
                None => return false,
            },
            // `return f();` in a unit function still compiles as `return;`.
            K::RETURN_EXPR => return returning_fn_returns_value(&parent),
            // `_ = f();` discards the value like `let _ = f();`.
            K::BIN_EXPR => {
                let discards = ast::BinExpr::cast(parent.clone()).is_some_and(|expr| {
                    matches!(expr.op_kind(), Some(ast::BinaryOp::Assignment { op: None }))
                        && matches!(expr.lhs(), Some(ast::Expr::UnderscoreExpr(_)))
                        && expr.rhs().is_some_and(|rhs| rhs.syntax() == &node)
                });
                return !discards;
            }
            K::IF_EXPR | K::WHILE_EXPR => {
                let is_condition = parent
                    .children()
                    .find_map(ast::Expr::cast)
                    .is_some_and(|condition| condition.syntax() == &node);
                if is_condition {
                    return true;
                }
                // A `while` body's value is discarded; an `if` branch's
                // value is the `if` expression's value.
                if parent.kind() == K::WHILE_EXPR {
                    return false;
                }
            }
            K::MATCH_EXPR => {
                let is_scrutinee = ast::MatchExpr::cast(parent.clone())
                    .and_then(|expr| expr.expr())
                    .is_some_and(|scrutinee| scrutinee.syntax() == &node);
                if is_scrutinee {
                    return true;
                }
            }
            K::FOR_EXPR => {
                return ast::ForExpr::cast(parent)
                    .and_then(|expr| expr.iterable())
                    .is_some_and(|iterable| iterable.syntax() == &node);
            }
            K::MATCH_ARM => {
                let is_arm_value = ast::MatchArm::cast(parent.clone())
                    .and_then(|arm| arm.expr())
                    .is_some_and(|value| value.syntax() == &node);
                if !is_arm_value {
                    return false;
                }
            }
            K::MATCH_GUARD
            | K::LET_EXPR
            | K::PREFIX_EXPR
            | K::ARG_LIST
            | K::METHOD_CALL_EXPR
            | K::CALL_EXPR
            | K::FIELD_EXPR
            | K::INDEX_EXPR
            | K::RECORD_EXPR_FIELD
            | K::TUPLE_EXPR
            | K::ARRAY_EXPR
            | K::RANGE_EXPR => return true,
            K::LET_STMT => {
                let Some(stmt) = ast::LetStmt::cast(parent) else {
                    return false;
                };
                let is_initializer = stmt
                    .initializer()
                    .is_some_and(|init| init.syntax() == &node);
                return is_initializer && stmt.pat().is_some_and(|pat| !pat_discards_value(&pat));
            }
            _ => return false,
        }
        node = parent;
    }
    false
}

/// Whether a function declares a non-unit return type. `()` written with
/// spaces or comments is still unit. A same-module `type X = ();` alias
/// used as a bare path is unit too (#7101); qualified paths, generics,
/// chained aliases, and associated types stay unresolved and read as a
/// value.
fn fn_returns_value(function: &ra_ap_syntax::SyntaxNode) -> bool {
    ast::Fn::cast(function.clone())
        .and_then(|function| function.ret_type())
        .and_then(|ret| ret.ty())
        .is_some_and(|ty| type_returns_value(&ty, function))
}

fn type_returns_value(ty: &ast::Type, function: &ra_ap_syntax::SyntaxNode) -> bool {
    match ty {
        ast::Type::TupleType(tuple) => tuple.fields().next().is_some(),
        ast::Type::PathType(path) => !same_module_unit_alias(path, function),
        _ => true,
    }
}

fn type_is_unit_tuple(ty: Option<ast::Type>) -> bool {
    matches!(ty, Some(ast::Type::TupleType(tuple)) if tuple.fields().next().is_none())
}

/// Identifier spelling with one optional `r#` prefix removed. `Unit` and
/// `r#Unit` are the same ident; two prefixes are left as-is.
fn ident_name(spelling: &str) -> &str {
    cfg_predicates::rust_ident_name(spelling)
}

/// Whether `line` is an inline `expect!` / `expect_file!` comparison against
/// an expected value (`assert_eq`, `assert_debug_eq`, or `assert_json_eq`),
/// including single-bracket and harmlessly spaced spellings (#7878).
pub(crate) fn is_expect_test_comparison_line(line: &str) -> bool {
    !expect_test_comparison_receiver_offsets(line).is_empty()
}

/// The byte offset in `line` where the receiver of each comparison
/// [`is_expect_test_comparison_line`] accepts begins, so a caller holding the
/// enclosing body can check that receiver's lexical context (#7878).
pub(crate) fn expect_test_comparison_receiver_offsets(line: &str) -> Vec<usize> {
    let normalized: String = line.chars().filter(|ch| !ch.is_whitespace()).collect();
    if !(normalized.contains("expect![") || normalized.contains("expect_file![")) {
        return Vec::new();
    }
    const PREFIX: &str = "fn __ripr_snapshot_check() {\n";
    let wrapped = format!("{PREFIX}{line}\n}}");
    let Some(parse) = parse_clean_source_file(&wrapped) else {
        return Vec::new();
    };
    let accepted = parse.tree().syntax().descendants().filter_map(ast::MethodCallExpr::cast).filter(|call| {
        let supported_method = call.name_ref().is_some_and(|name| {
            matches!(name.text(), "assert_eq" | "assert_debug_eq" | "assert_json_eq")
        });
        let bracket_receiver = matches!(call.receiver(), Some(ast::Expr::MacroExpr(receiver))
            if receiver.macro_call().and_then(|mac| mac.token_tree()).is_some_and(|tree|
                tree.syntax().first_token().is_some_and(|token| token.kind() == SyntaxKind::L_BRACK)));
        let in_closure = call.syntax().ancestors().any(|node| ast::ClosureExpr::cast(node).is_some());
        supported_method && bracket_receiver && !in_closure && expect_test_receiver(call).is_some()
    });
    accepted
        .filter_map(|call| {
            let start = usize::from(call.receiver()?.syntax().text_range().start());
            start.checked_sub(PREFIX.len())
        })
        .collect()
}

/// Bare `Unit` in `fn run() -> Unit`, with no qualifier, turbofish, or `Self`.
fn bare_type_path_name(path_type: &ast::PathType) -> Option<String> {
    let path = path_type.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    let segment = path.segment()?;
    if segment.generic_arg_list().is_some() {
        return None;
    }
    let name_ref = segment.name_ref()?;
    let name = ident_name(name_ref.text()).to_string();
    (name != "Self").then_some(name)
}

fn enclosing_module_item_list(
    function: &ra_ap_syntax::SyntaxNode,
) -> Option<ra_ap_syntax::SyntaxNode> {
    use ra_ap_syntax::SyntaxKind as K;
    // Nested `fn` items can see an outer function's body aliases, which this
    // syntax walk does not resolve. Stop at the enclosing `fn` so a
    // block-local `type Unit = u32` cannot be overridden by a module
    // `type Unit = ()`. Const/static initializer blocks and other block
    // expressions can also bind a local alias; stop there too. Methods
    // still continue through `ASSOC_ITEM_LIST` to the module list. Extern
    // blocks use `EXTERN_ITEM_LIST`, not `ITEM_LIST`.
    for ancestor in function.ancestors().skip(1) {
        match ancestor.kind() {
            K::FN | K::BLOCK_EXPR | K::CONST | K::STATIC => return None,
            K::SOURCE_FILE | K::ITEM_LIST => return Some(ancestor),
            _ => {}
        }
    }
    None
}

fn generic_params_include_name(params: &ast::GenericParamList, name: &str) -> bool {
    params.type_or_const_params().any(|param| match param {
        ast::TypeOrConstParam::Type(type_param) => type_param
            .name()
            .is_some_and(|param_name| ident_name(param_name.text()) == name),
        ast::TypeOrConstParam::Const(_) => false,
    })
}

fn generic_type_param_named(function: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    use ra_ap_syntax::SyntaxKind as K;
    if ast::Fn::cast(function.clone())
        .and_then(|function| function.generic_param_list())
        .is_some_and(|params| generic_params_include_name(&params, name))
    {
        return true;
    }
    for ancestor in function.ancestors().skip(1) {
        match ancestor.kind() {
            K::FN | K::SOURCE_FILE | K::ITEM_LIST => return false,
            K::IMPL => {
                return ast::Impl::cast(ancestor)
                    .and_then(|item| item.generic_param_list())
                    .is_some_and(|params| generic_params_include_name(&params, name));
            }
            K::TRAIT => {
                return ast::Trait::cast(ancestor)
                    .and_then(|item| item.generic_param_list())
                    .is_some_and(|params| generic_params_include_name(&params, name));
            }
            _ => {}
        }
    }
    false
}

fn assoc_type_named(function: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    use ra_ap_syntax::SyntaxKind as K;
    function.parent().is_some_and(|parent| {
        parent.kind() == K::ASSOC_ITEM_LIST
            && parent
                .children()
                .filter_map(ast::TypeAlias::cast)
                .any(|alias| {
                    alias
                        .name()
                        .is_some_and(|alias_name| ident_name(alias_name.text()) == name)
                })
    })
}

fn meta_ident_name(meta: &ast::Meta) -> Option<String> {
    let name = meta.simple_name()?;
    Some(ident_name(&name).to_string())
}

/// Built-in attrs that cannot rewrite a type alias or a function return.
/// Anything else — `cfg`, an unparsed `cfg_attr` leaf, a qualified path,
/// or a proc-macro-like ident — is refused. `cfg_attr` is unwrapped first
/// so introduced `allow` / `doc` / `expect` / `inline` still count as unit.
fn attr_refuses_unit_alias(attribute: &ast::Attr) -> bool {
    attribute
        .skip_cfg_attrs()
        .iter()
        .any(meta_refuses_unit_alias)
}

fn meta_refuses_unit_alias(meta: &ast::Meta) -> bool {
    if matches!(meta, ast::Meta::CfgMeta(_)) {
        return true;
    }
    !matches!(
        meta_ident_name(meta).as_deref(),
        Some(
            "doc"
                | "allow"
                | "expect"
                | "warn"
                | "deny"
                | "forbid"
                | "deprecated"
                | "must_use"
                | "inline"
                | "cold"
                | "track_caller"
                | "no_mangle"
        ),
    )
}

fn attrs_refuse_unit_alias(mut attrs: impl Iterator<Item = ast::Attr>) -> bool {
    attrs.any(|attribute| attr_refuses_unit_alias(&attribute))
}

fn type_alias_has_refusing_attr(alias: &ast::TypeAlias) -> bool {
    attrs_refuse_unit_alias(alias.attrs())
}

/// A proc-macro on the function or an enclosing impl/trait/module can
/// rewrite the return type while leaving `-> Unit` in the unexpanded tree.
/// Continue through `ITEM_LIST` so an inline `mod` attribute is visible.
fn fn_or_enclosing_item_refuses_unit_alias(function: &ra_ap_syntax::SyntaxNode) -> bool {
    use ra_ap_syntax::SyntaxKind as K;
    if ast::Fn::cast(function.clone()).is_some_and(|item| attrs_refuse_unit_alias(item.attrs())) {
        return true;
    }
    for ancestor in function.ancestors().skip(1) {
        match ancestor.kind() {
            K::FN | K::SOURCE_FILE => return false,
            K::ITEM_LIST => {}
            K::MODULE
                if ast::Module::cast(ancestor.clone())
                    .is_some_and(|item| attrs_refuse_unit_alias(item.attrs())) =>
            {
                return true;
            }
            K::IMPL
                if ast::Impl::cast(ancestor.clone())
                    .is_some_and(|item| attrs_refuse_unit_alias(item.attrs())) =>
            {
                return true;
            }
            K::TRAIT
                if ast::Trait::cast(ancestor.clone())
                    .is_some_and(|item| attrs_refuse_unit_alias(item.attrs())) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn path_last_segment_name(path: &ast::Path) -> Option<String> {
    let name_ref = path.segment()?.name_ref()?;
    Some(ident_name(name_ref.text()).to_string())
}

/// Whether `tree` binds `name` in its scope, by its own last segment or by a
/// rename. A glob names nothing here.
pub(in crate::analysis) fn use_tree_binds_name(tree: &ast::UseTree, name: &str) -> bool {
    if let Some(rename) = tree.rename() {
        return rename
            .name()
            .is_some_and(|rename_name| ident_name(rename_name.text()) == name);
    }
    if tree.star_token().is_some() {
        return false;
    }
    if let Some(list) = tree.use_tree_list() {
        return list
            .use_trees()
            .any(|child| use_tree_binds_name(&child, name));
    }
    tree.path()
        .and_then(|path| path_last_segment_name(&path))
        .is_some_and(|segment| segment == name)
}

fn item_list_use_binds_name(items: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    items.children().filter_map(ast::Use::cast).any(|use_item| {
        use_item
            .use_tree()
            .is_some_and(|tree| use_tree_binds_name(&tree, name))
    })
}

/// Syntax-only: a same-module `type Name = ();` (or `( )`) whose name
/// matches a bare return path, including one `r#` prefix. Aliases in other
/// modules, associated types, a function or impl/trait type parameter of
/// the same name, a further alias of that name, nested functions,
/// cfg-gated aliases, unknown or proc-macro-like attributes on the alias,
/// function, or enclosing impl/trait/module, and a competing same-name
/// `use` stay unresolved.
fn same_module_unit_alias(path_type: &ast::PathType, function: &ra_ap_syntax::SyntaxNode) -> bool {
    let Some(name) = bare_type_path_name(path_type) else {
        return false;
    };
    if assoc_type_named(function, &name)
        || generic_type_param_named(function, &name)
        || fn_or_enclosing_item_refuses_unit_alias(function)
    {
        return false;
    }
    let Some(items) = enclosing_module_item_list(function) else {
        return false;
    };
    if item_list_use_binds_name(&items, &name) {
        return false;
    }
    let mut saw_unit = false;
    for child in items.children() {
        let Some(alias) = ast::TypeAlias::cast(child) else {
            continue;
        };
        let Some(alias_name) = alias.name() else {
            continue;
        };
        if ident_name(alias_name.text()) != name.as_str() {
            continue;
        }
        if alias.generic_param_list().is_some()
            || !type_is_unit_tuple(alias.ty())
            || type_alias_has_refusing_attr(&alias)
        {
            return false;
        }
        saw_unit = true;
    }
    saw_unit
}

/// Whether the function a `return` leaves returns a value. A `return`
/// inside a closure or async block leaves that body instead, whose type is
/// not checked here, so it reads as unconsumed.
fn returning_fn_returns_value(return_expr: &ra_ap_syntax::SyntaxNode) -> bool {
    use ra_ap_syntax::SyntaxKind as K;
    for ancestor in return_expr.ancestors().skip(1) {
        match ancestor.kind() {
            K::FN => return fn_returns_value(&ancestor),
            K::CLOSURE_EXPR => return false,
            K::BLOCK_EXPR
                if ast::BlockExpr::cast(ancestor.clone())
                    .is_some_and(|block| block.async_token().is_some()) =>
            {
                return false;
            }
            _ => {}
        }
    }
    false
}

/// The `loop` or labeled block whose value a `break` supplies. A `break`
/// out of `while` or `for`, or one whose target is not found before a
/// closure, async block or function boundary, has no value target.
fn break_value_target(break_expr: &ra_ap_syntax::SyntaxNode) -> Option<ra_ap_syntax::SyntaxNode> {
    use ra_ap_syntax::SyntaxKind as K;
    let wanted = ast::BreakExpr::cast(break_expr.clone())?
        .lifetime()
        .map(|lifetime| lifetime.syntax().text().to_string());
    for ancestor in break_expr.ancestors().skip(1) {
        let label = || {
            ancestor
                .children()
                .find_map(ast::Label::cast)
                .and_then(|label| label.lifetime())
                .map(|lifetime| lifetime.syntax().text().to_string())
        };
        match ancestor.kind() {
            K::FN | K::CLOSURE_EXPR => return None,
            K::BLOCK_EXPR
                if ast::BlockExpr::cast(ancestor.clone())
                    .is_some_and(|block| block.async_token().is_some()) =>
            {
                return None;
            }
            K::BLOCK_EXPR if wanted.is_some() && label() == wanted => return Some(ancestor),
            K::LOOP_EXPR | K::WHILE_EXPR | K::FOR_EXPR if wanted.is_none() || label() == wanted => {
                return (ancestor.kind() == K::LOOP_EXPR).then_some(ancestor);
            }
            _ => {}
        }
    }
    None
}

/// `let _ = f()` and `let _unused = f()` keep the call only for its effect.
fn pat_discards_value(pat: &ast::Pat) -> bool {
    match pat {
        ast::Pat::WildcardPat(_) => true,
        ast::Pat::IdentPat(ident) => ident
            .name()
            .is_some_and(|name| name.text().starts_with('_')),
        _ => false,
    }
}

fn call_is_argument(call: &ast::CallExpr) -> bool {
    call.syntax()
        .parent()
        .and_then(ast::ArgList::cast)
        .is_some()
}

/// #18664: a call that is the sole argument of an `Err(..)` construction
/// (`Err(E::Code(8))`, `Result::Err(..)`, `Err::<T, E>(..)`) is the error
/// payload, whatever its type is named. Without this, only payloads whose
/// text happens to contain `Error::` got their own error-path shape, so a
/// multi-line `Err(\n    E::Code(8),\n)` payload edit was judged by the line
/// text when the enum was named `E` and by the payload when it was named
/// `PayError`.
fn call_is_err_payload(call: &ast::CallExpr) -> bool {
    let Some(arguments) = call.syntax().parent().and_then(ast::ArgList::cast) else {
        return false;
    };
    if arguments.args().count() != 1 {
        return false;
    }
    let Some(ast::Expr::PathExpr(callee)) = arguments
        .syntax()
        .parent()
        .and_then(ast::CallExpr::cast)
        .and_then(|outer| outer.expr())
    else {
        return false;
    };
    let Some(path) = callee.path() else {
        return false;
    };
    let names_err = path
        .segment()
        .and_then(|segment| segment.name_ref())
        .is_some_and(|name| name.text() == "Err");
    // Bare `Err` or a `..Result::Err` path; `Other::Err(..)` names another
    // enum's variant and is not the error exit.
    let result_qualified = match path.qualifier() {
        None => true,
        Some(qualifier) => qualifier
            .segment()
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| name.text() == "Result"),
    };
    names_err && result_qualified
}

fn is_tail_return_value_text(text: &str) -> bool {
    let trimmed = text.trim_start();
    !trimmed.is_empty()
        && !trimmed.starts_with("if ")
        && !trimmed.starts_with("match ")
        && !trimmed.starts_with("while ")
        && !trimmed.starts_with("for ")
        && !trimmed.starts_with("loop ")
}

fn has_error_path_text(text: &str) -> bool {
    text.contains("Err(")
        || text.contains("Error::")
        || text.contains("map_err")
        || text.contains("bail!")
        || text.contains("anyhow!")
        // #6695: a `return`/tail `x.ok_or(Type::Variant)?` returns that error.
        // Same fail-closed reader as the seam identity, so `E::Bad` is
        // recognised without an `Error` suffix (PR #6786 review, Devin).
        || (text.contains(".ok_or")
            && crate::analysis::classify::changed_error_variant(text).is_some())
}

fn has_effect_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        ".save(",
        ".publish(",
        ".send(",
        ".write(",
        ".insert(",
        ".push(",
        ".remove(",
        ".delete(",
        ".emit(",
        ".increment(",
        "metrics.",
        "log::",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// The expect-test comparison methods, called on an `expect![[..]]` or
/// `expect_file![..]` value (bare or `expect_test::` qualified).
const EXPECT_TEST_COMPARISONS: &[&str] = &["assert_eq", "assert_debug_eq"];

pub(crate) fn is_expect_test_comparison(call: &ast::MethodCallExpr) -> bool {
    call.name_ref().is_some_and(|name| {
        EXPECT_TEST_COMPARISONS
            .iter()
            .any(|known| name.text() == *known)
    }) && expect_test_receiver(call).is_some()
}

/// The receiver macro's path (`expect`, `expect_test::expect`, `expect_file`
/// or `expect_test::expect_file`) when an expect-test comparison's receiver
/// is that macro's invocation.
pub(crate) fn expect_test_receiver(call: &ast::MethodCallExpr) -> Option<String> {
    let ast::Expr::MacroExpr(receiver) = call.receiver()? else {
        return None;
    };
    let path = receiver
        .macro_call()?
        .path()?
        .syntax()
        .text()
        .to_string()
        .replace(' ', "");
    matches!(
        path.as_str(),
        "expect" | "expect_test::expect" | "expect_file" | "expect_test::expect_file"
    )
    .then_some(path)
}

fn is_effect_call_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "save"
            | "publish"
            | "send"
            | "write"
            | "insert"
            | "push"
            | "remove"
            | "delete"
            | "emit"
            | "increment"
    )
}

fn extract_parser_oracles(
    function: &ast::Fn,
    text: &str,
    line_index: &LineIndex,
    drop_in_scope: DropInScope,
    decls: &LazyDecls,
) -> Vec<OracleFact> {
    // RIPR-SPEC-0106 (Part A): pre-scan the function body for `unwrap_err`/
    // `expect_err` variable bindings so assertions on those variables can be
    // upgraded to ExactErrorVariant.
    let original_function_text = function.syntax().text().to_string();
    let function_text = crate::analysis::extract::property_macros::property_safe_scanner_text(
        &original_function_text,
    );
    let bound_error_vars = unwrap_err_bound_variables(&function_text);
    let call_results = call_result_variables(&function_text);
    let function_offset = function.syntax().text_range().start();
    let scope = crate::analysis::extract::PlaceholderScope::from_node(
        function.syntax(),
        &function_text,
        usize::from(function_offset),
    );

    let bool_locals = crate::analysis::extract::BoolLocals::new(function.syntax());
    let mut assertions = Vec::new();
    for macro_call in function
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
    {
        let Some(path) = macro_call.path() else {
            continue;
        };
        let macro_name = path.syntax().text().to_string().replace(' ', "");
        if !is_assertion_macro(&macro_name)
            || qualified_drop_in_parser_rebound(&macro_name, function.syntax(), drop_in_scope)
        {
            continue;
        }
        let range = macro_call.syntax().text_range();
        let assertion_text = slice_macro_call_text(text, range.start(), range.end());
        let mut classification = classify_assertion_with(&assertion_text, decls.get());
        // Upgrade exact assertions on unwrap_err-bound variables to
        // ExactErrorVariant when the assertion pins a specific error result
        // (RIPR-SPEC-0106, Part A). Constructor-payload equality reaches this
        // point as WholeObjectEquality. An assertion RIPR-SPEC-0231 weakened
        // is never upgraded, matching the line-scan path in `scan.rs`.
        if matches!(
            classification.kind,
            OracleKind::ExactValue | OracleKind::WholeObjectEquality
        ) && classification.strength == OracleStrength::Strong
            && (is_unwrap_err_bound_error_assertion(&assertion_text, &bound_error_vars)
                || is_inline_unwrap_err_error_assertion(&assertion_text)
                || is_bound_result_error_assertion(&assertion_text, &call_results))
        {
            classification.kind = OracleKind::ExactErrorVariant;
            classification.strength = OracleStrength::Strong;
        }
        let classification = without_unfilled_expected(
            classification,
            &assertion_text,
            &scope.at(usize::from(range.start() - function_offset)),
        );
        // #16296: `let ok = value > 0; assert_eq!(ok, true)` asserts `value > 0`.
        let classification = crate::analysis::extract::with_bool_local_inlined(
            classification,
            &assertion_text,
            &bool_locals,
            decls.get(),
        );
        assertions.push(OracleFact {
            line: line_index.line(range.start()),
            kind: classification.kind,
            strength: classification.strength,
            observed_tokens: extract_identifier_tokens(&assertion_text),
            text: assertion_text,
            ok_value_observed: None,
        });
    }

    for method_call in function
        .syntax()
        .descendants()
        .filter_map(ast::MethodCallExpr::cast)
    {
        let Some(name) = method_call
            .name_ref()
            .map(|name| name.syntax().text().to_string())
        else {
            continue;
        };
        // RIPR-SPEC-0227: `unwrap()` / `expect()` panic on the `Err` side
        // and read smoke; an `unwrap_err()` or `expect_err(..)` whose value
        // is never compared
        // panics on the `Ok` side, so it observes the `Err` side
        // (decision 2). Its statement shape is decided by the same
        // `uncompared_unwrap_err` the line scanner uses.
        let (kind, strength) = match name.as_str() {
            "unwrap" | "expect" => (OracleKind::SmokeOnly, OracleStrength::Smoke),
            "unwrap_err" | "expect_err" if uncompared_unwrap_err_statement(&method_call, text) => {
                (OracleKind::BroadError, OracleStrength::Weak)
            }
            _ => continue,
        };
        let range = method_call.syntax().text_range();
        let text = slice_text(text, range.start(), range.end())
            .trim()
            .trim_end_matches(';')
            .to_string();
        assertions.push(OracleFact {
            line: line_index.line(range.start()),
            kind,
            strength,
            observed_tokens: extract_identifier_tokens(&text),
            text,
            ok_value_observed: None,
        });
    }

    for call in function
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(is_result_expect_err_ufcs)
    {
        if !uncompared_unwrap_err_statement(&call, text) {
            continue;
        }
        let range = call.syntax().text_range();
        let call_text = slice_text(text, range.start(), range.end())
            .trim()
            .trim_end_matches(';')
            .to_string();
        assertions.push(OracleFact {
            line: line_index.line(range.start()),
            kind: OracleKind::BroadError,
            strength: OracleStrength::Weak,
            observed_tokens: extract_identifier_tokens(&call_text),
            text: call_text,
            ok_value_observed: None,
        });
    }

    // #6578: an expect-test comparison (`expect![[..]].assert_eq(actual)`)
    // is a method call on the macro's value, which the macro walk above never
    // sees. Its whole expression is the oracle, graded `snapshot` / medium
    // (RIPR-SPEC-0231 step 6); the line scan below must
    // not also read the `.assert_debug_eq(..)` continuation of a multi-line
    // expectation as an assertion of its own. #7911: drop only that
    // continuation (or a duplicate of the comparison), not a sibling
    // oracle that shares a line.
    let mut expect_test_comparisons = Vec::new();
    for method_call in function
        .syntax()
        .descendants()
        .filter_map(ast::MethodCallExpr::cast)
        .filter(is_expect_test_comparison)
        // Only a statement or the tail of the function's own body: nested
        // in `ready || { .. }`, a branch or a closure it may never run,
        // which the classifier cannot see from the call text alone. The
        // line scan below still reads those lines as it always has.
        .filter(|call| {
            let Some(parent) = call.syntax().parent() else {
                return false;
            };
            let list = if parent.kind() == ra_ap_syntax::SyntaxKind::EXPR_STMT {
                parent.parent()
            } else {
                Some(parent)
            };
            list.is_some_and(|list| {
                function
                    .body()
                    .and_then(|body| body.stmt_list())
                    .is_some_and(|own| own.syntax() == &list)
            })
        })
    {
        let range = method_call.syntax().text_range();
        let assertion_text = slice_macro_call_text(text, range.start(), range.end());
        // The parser verified the comparison's shape, so its `snapshot` /
        // medium grade does not depend on the substring recognizer's
        // spelling (`expect![..]`, `expect! [[..]]`, `.assert_eq (..)`, a
        // call split across lines). That grade is a ceiling: a weaker
        // reading of the compared value (a tautology, a broad `is_err()`)
        // is kept, as the line scan keeps it.
        let classification = classify_assertion_with(&assertion_text, decls.get());
        let (kind, strength) = if matches!(
            classification.strength,
            OracleStrength::Weak | OracleStrength::Smoke | OracleStrength::None
        ) {
            (classification.kind, classification.strength)
        } else {
            (OracleKind::Snapshot, OracleStrength::Medium)
        };
        // #14882: lower after the ceiling, or its fallback would turn an
        // unfilled `todo!()` compared value back into a medium snapshot.
        let (kind, strength) = without_unfilled_expected_parts(
            kind,
            strength,
            &assertion_text,
            &scope.at(usize::from(range.start() - function_offset)),
        );
        let line = line_index.line(range.start());
        expect_test_comparisons.push((
            line..=line_index.line_for_range_end(range.end()),
            assertion_text.clone(),
        ));
        assertions.push(OracleFact {
            line,
            kind,
            strength,
            observed_tokens: extract_identifier_tokens(&assertion_text),
            text: assertion_text,
            ok_value_observed: None,
        });
    }

    let function_start = line_index.line(function.syntax().text_range().start());
    // #3284: terminal Err-return guards credit as their assertion twins
    // on the parser path too, so both adapters agree.
    for oracle in err_return_guard_oracles(&function_text, function_start, &scope) {
        assertions.push(oracle);
    }
    // #3727 Slice A: parser-backed shadow facts over the scanned text. The
    // guarded scan runs over `function_text` (the AST node text, which
    // includes the attribute lines) and its use-site coordinate counts
    // 0-based lines from the TOP of that text, so the facts must share
    // that base: `line_of` maps to function_text lines and the base is
    // line 1, making `LetBindingFact.line` a 0-based function_text line —
    // the same verdict the lexical scanner over the same text would reach
    // (#3739 review, coderabbit h6cfG: with a fn-keyword base, attribute
    // lines shifted the let coordinates and a binding AFTER a guarded
    // match could suppress that earlier oracle).
    let node_start = function.syntax().text_range().start();
    let local_line_index = LineIndex::new(&function_text);
    let (nested_fn_names, let_bindings) = collect_body_shadow_facts(
        function,
        &|offset| local_line_index.line(offset - node_start),
        1,
    );
    // #3709: guarded Result matches over direct callee results are extracted
    // by the dedicated scanner, which owns the whole statement — the
    // line-scanned statement joiner must not also swallow the match block
    // through the `expect_` name sniff.
    let guarded_matches = guarded_result_match_scan_with_shadow_authority(
        &function_text,
        function_start,
        ShadowAuthority::ParserBodyFacts {
            nested_fn_names: &nested_fn_names,
            let_bindings: &let_bindings,
        },
    );
    for mut oracle in extract_line_scanned_oracles(&function_text, function_start)
        .into_iter()
        .filter(|oracle| !guarded_matches.match_start_lines.contains(&oracle.line))
        .filter(|oracle| {
            !expect_test_comparisons.iter().any(|(lines, comparison)| {
                lines.contains(&oracle.line)
                    && is_expect_test_continuation(&oracle.text, comparison)
            })
        })
    {
        // #14810 round 3: the line-scanned path must lower an assertion that
        // names an unfilled placeholder local, exactly as the parser path
        // does. Without this an `ensure!`-style helper keeps strong credit
        // while the same assertion through the parser reads unknown.
        let (kind, strength) = without_unfilled_expected_parts(
            oracle.kind,
            oracle.strength,
            &oracle.text,
            &scope.on_line(&function_text, oracle.line - function_start, &oracle.text),
        );
        // #16296: the scanned copy of a compared bool local is lowered the
        // same way, so a trailing comment that keeps the two texts apart
        // cannot restore the exact reading.
        let lowered = crate::analysis::extract::with_bool_local_inlined(
            crate::analysis::extract::OracleClassification { kind, strength },
            &oracle.text,
            &bool_locals,
            decls.get(),
        );
        oracle.kind = lowered.kind;
        oracle.strength = lowered.strength;
        assertions.push(oracle);
    }
    for oracle in guarded_matches.oracles {
        assertions.push(oracle);
    }
    // RIPR-SPEC-0231 rule 8 (#7638): the line scanner's reach reading, so
    // both adapters drop the same never-executed statements.
    retain_reached_oracles(&mut assertions, &function_text, function_start);

    assertions.sort_by(|a, b| a.line.cmp(&b.line).then(a.text.cmp(&b.text)));
    assertions.dedup_by(|a, b| a.line == b.line && a.text == b.text);
    assertions
}

/// True when a line-scanned oracle is the parsed expect-test comparison
/// itself or only its `.assert_*` continuation, not a sibling assertion
/// sharing a line (#7911). A custom helper such as `assert_eq(&render(4))`
/// can be a text suffix of the comparison without being that continuation.
fn is_expect_test_continuation(oracle_text: &str, comparison_text: &str) -> bool {
    let oracle = oracle_text.trim().trim_end_matches(';').trim();
    let comparison = comparison_text.trim().trim_end_matches(';').trim();
    if oracle.is_empty() {
        return false;
    }
    if comparison == oracle {
        return true;
    }
    comparison.ends_with(oracle)
        && oracle.strip_prefix('.').is_some_and(|rest| {
            EXPECT_TEST_COMPARISONS
                .iter()
                .any(|name| rest.starts_with(name))
        })
}

/// Whether this `unwrap_err()` / `expect_err(..)` call is the whole value of
/// a statement that never compares it (RIPR-SPEC-0227 decision 2): the
/// statement text and the rest of the enclosing block go through
/// `uncompared_unwrap_err`, so both adapters admit the same shapes. Method
/// calls and UFCS `Result::expect_err(<call>, <msg>)` share this gate.
fn uncompared_unwrap_err_statement(expr: &impl AstNode, text: &str) -> bool {
    let Some(statement) = expr.syntax().parent() else {
        return false;
    };
    if ast::LetStmt::cast(statement.clone()).is_none()
        && ast::ExprStmt::cast(statement.clone()).is_none()
    {
        return false;
    }
    let range = statement.text_range();
    let statement_text = slice_text(text, range.start(), range.end());
    let block_end = statement
        .parent()
        .map_or(range.end(), |block| block.text_range().end());
    let rest = slice_text(text, range.end(), block_end);
    crate::analysis::extract::uncompared_unwrap_err(&statement_text, &rest).is_some_and(|value| {
        let call = expr.syntax().text().to_string();
        value.split_whitespace().eq(call.split_whitespace())
    })
}

fn is_result_expect_err_ufcs(call: &ast::CallExpr) -> bool {
    let Some(ast::Expr::PathExpr(path_expr)) = call.expr() else {
        return false;
    };
    let Some(path) = path_expr.path() else {
        return false;
    };
    let Some(name) = path.segment().and_then(|segment| segment.name_ref()) else {
        return false;
    };
    name.text() == "expect_err"
        && path
            .qualifier()
            .and_then(|qualifier| qualifier.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|qualifier| qualifier.text() == "Result")
}

/// Token-local leaf form of [`is_assertion_macro`] for scanners that see
/// one path segment at a time: the exact built-in assertion names plus the
/// supported snapshot-macro naming boundary (`*_snapshot`). The
/// source-side `contains("snapshot")` rule is deliberately NOT carried
/// over — a leaf ident like `snapshot_helper` must not classify, while
/// `assert_snapshot` / `assert_json_snapshot` do.
pub(crate) fn is_assertion_macro_leaf(name: &str) -> bool {
    // `matches!` computes a bool. Only an asserting wrapper observes it;
    // admitting the computation itself credits discarded values (#5713).
    matches!(
        name,
        "assert" | "assert_eq" | "assert_ne" | "assert_matches"
    ) || name.ends_with("snapshot")
}

pub(crate) fn is_assertion_macro(macro_name: &str) -> bool {
    let macro_name = drop_in_assertion_leaf(macro_name).unwrap_or(macro_name);
    matches!(
        macro_name,
        "assert" | "assert_eq" | "assert_ne" | "assert_matches"
    ) || macro_name.starts_with("insta::assert")
        || macro_name.contains("snapshot")
}

/// Crates whose path-qualified assertion macros keep the std semantics:
/// `pretty_assertions` and `similar_asserts` only change the failure diff,
/// `std`/`core` are the built-ins, and `assert_matches` exports the
/// std-shaped `assert_matches!`. Any other crate path stays unadmitted, so
/// an unknown `other::assert_eq!` never gains assertion authority.
const DROP_IN_ASSERTION_CRATES: &[&str] = &[
    "std",
    "core",
    "pretty_assertions",
    "similar_asserts",
    "assert_matches",
];

/// The leaf of `crate::leaf` when `crate` is a known drop-in assertion crate.
/// The owner-return admission gate shares it, so a qualified drop-in
/// `assert_eq!` faces the same execution admission as a bare one.
pub(crate) fn drop_in_assertion_leaf(macro_name: &str) -> Option<&str> {
    let path = macro_name.strip_prefix("::").unwrap_or(macro_name);
    let (crate_name, leaf) = path.split_once("::")?;
    (DROP_IN_ASSERTION_CRATES.contains(&crate_name) && !leaf.contains("::")).then_some(leaf)
}

/// Whether the tree a parser oracle is read from is the function's whole
/// source file, so a drop-in crate root can be checked against the file's own
/// bindings.
#[derive(Clone, Copy)]
enum DropInScope {
    WholeFile,
    /// A re-parse of the function text alone: the file is not visible.
    Unknown,
}

/// Nonrecursive whole-file root proof for each qualified statement macro.
/// Unknown glob roots remain unproved.
pub(crate) fn assertion_root_binding_is_unrebound(
    path: &str,
    node: &ra_ap_syntax::SyntaxNode,
) -> bool {
    drop_in_assertion_leaf(path).is_some()
        && !drop_in_root_may_be_rebound(path, node, DropInScope::WholeFile)
        && node.ancestors().last().is_some_and(|file| {
            !file
                .descendants()
                .filter_map(ast::UseTree::cast)
                .any(|tree| tree.star_token().is_some())
        })
}

/// Explicit `std::` / `core::` spellings whose root is not shadowed by a
/// file-local `mod std` / `mod core` or `extern crate .. as std`. Foreign
/// crate globs are not considered here; see [`std_macro_root_is_unrebound`]
/// for the workspace proof that pins a later `std::assert_eq!` (#7857, #21935).
pub(crate) fn std_macro_explicit_root_unrebound(
    path: &str,
    node: &ra_ap_syntax::SyntaxNode,
) -> bool {
    let unrooted = path.strip_prefix("::").unwrap_or(path);
    matches!(unrooted.split_once("::"), Some(("std" | "core", leaf)) if !leaf.contains("::"))
        && !drop_in_root_may_be_rebound(path, node, DropInScope::WholeFile)
        && assertion_root_is_available(path, node)
}

/// Whether a `std::`- or `core::`-qualified macro path (`std::assert_eq`,
/// `::core::assert`) names the standard macro as far as its file shows
/// (#7857). The root must pass the drop-in rebinding checks and be
/// available, and every glob import in the file must read an in-file
/// module (`self::*`, or `super::*` inside an inline module), so no glob
/// brings a `std` or `core` item from another file. Other drop-in crates
/// (`pretty_assertions::`) also need a manifest check, which this file-local
/// proof cannot make, so they stay unproved here.
pub(crate) fn std_macro_root_is_unrebound(path: &str, node: &ra_ap_syntax::SyntaxNode) -> bool {
    std_macro_explicit_root_unrebound(path, node)
        && node.ancestors().last().is_some_and(|file| {
            file.descendants()
                .filter_map(ast::UseTree::cast)
                .filter(|tree| tree.star_token().is_some())
                .all(|tree| glob_reads_in_file_module(&tree))
        })
}

/// `use self::*;`, or `use super::*;` inside an inline module: a glob whose
/// source module is in the same file. Any other glob shape, including one
/// nested in a use list, is not established.
fn glob_reads_in_file_module(tree: &ast::UseTree) -> bool {
    let Some(path) = tree.path() else {
        return false;
    };
    if !tree
        .syntax()
        .parent()
        .is_some_and(|parent| ast::Use::can_cast(parent.kind()))
    {
        return false;
    }
    match path.syntax().text().to_string().as_str() {
        "self" => true,
        "super" => tree
            .syntax()
            .ancestors()
            .filter_map(ast::Module::cast)
            .any(|module| module.item_list().is_some()),
        _ => false,
    }
}

/// Qualified operand capture requires every statement macro in the same
/// function to retain its independently established binding.
pub(crate) fn assertion_root_is_unrebound(
    path: &str,
    node: &ra_ap_syntax::SyntaxNode,
    statement_bound: &dyn Fn(&ast::MacroCall) -> bool,
) -> bool {
    let function = node.ancestors().find_map(ast::Fn::cast);
    assertion_root_binding_is_unrebound(path, node)
        && node.ancestors().last().is_some_and(|file| {
            file.descendants()
                .filter_map(ast::MacroCall::cast)
                .filter(|call| call.syntax().ancestors().find_map(ast::Fn::cast) == function)
                .filter(crate::analysis::syntax::macro_call_is_statement)
                .all(|call| statement_bound(&call))
        })
}

/// Initial qualified capture keeps no-implicit-prelude contexts refused.
/// A no_std root supplies std only through an explicit unrenamed declaration.
pub(crate) fn assertion_root_is_available(path: &str, node: &ra_ap_syntax::SyntaxNode) -> bool {
    let Some((root, _)) = path.strip_prefix("::").unwrap_or(path).split_once("::") else {
        return false;
    };
    let Some(file) = node.ancestors().last() else {
        return false;
    };
    let attributes: Vec<_> = node
        .ancestors()
        .flat_map(|ancestor| ancestor.children().filter_map(ast::Attr::cast))
        .collect();
    let mentions = |name: &str| {
        attributes.iter().any(|attribute| {
            attribute
                .syntax()
                .descendants_with_tokens()
                .filter_map(|e| e.into_token())
                .any(|token| token.text() == name)
                && !cfg_predicates::attribute_is_known_inactive_prelude_flags(
                    &attribute.syntax().text().to_string(),
                )
        })
    };
    !mentions("no_implicit_prelude")
        && (root != "std"
            || !mentions("no_std")
            || file
                .children()
                .filter_map(ast::ExternCrate::cast)
                .any(|krate| {
                    krate.rename().is_none()
                        && crate::analysis::syntax::supported_targeted_item_context(krate.syntax())
                        && krate.name_ref().is_some_and(|name| name.text() == "std")
                }))
}

/// Parser oracle admission for qualified drop-in assertion paths. External
/// drop-in crates (`pretty_assertions::`, etc.) fail closed on any whole-file
/// glob import (#7641). Standard roots keep the existing parser path; their
/// glob and manifest checks stay in owner-pin admission.
fn qualified_drop_in_parser_rebound(
    macro_name: &str,
    node: &ra_ap_syntax::SyntaxNode,
    scope: DropInScope,
) -> bool {
    if drop_in_root_may_be_rebound(macro_name, node, scope) {
        return true;
    }
    let path = macro_name.strip_prefix("::").unwrap_or(macro_name);
    let Some((root, _)) = path.split_once("::") else {
        return false;
    };
    if matches!(root, "std" | "core") {
        return false;
    }
    drop_in_assertion_leaf(macro_name).is_some()
        && matches!(scope, DropInScope::WholeFile)
        && node.ancestors().last().is_some_and(|file| {
            file.descendants()
                .filter_map(ast::UseTree::cast)
                .any(|tree| tree.star_token().is_some())
        })
}

/// Whether a crate-qualified drop-in assertion (`pretty_assertions::assert_eq!`)
/// may name something other than the crate. It may when the file declares a
/// module or an `extern crate` rename with the root's name, imports another
/// item under it, or has an item-position macro call that could emit such a
/// binding; and always when the file is not visible. Any such binding
/// anywhere in the file refuses, without resolving which module it sits in,
/// so a local module that re-exports a non-checking `assert_eq` gains no
/// assertion authority. A binding in another file reached through a glob
/// import is refused at parser admission via
/// [`qualified_drop_in_parser_rebound`]; a Cargo package rename is not visible
/// here.
fn drop_in_root_may_be_rebound(
    macro_name: &str,
    node: &ra_ap_syntax::SyntaxNode,
    scope: DropInScope,
) -> bool {
    use ra_ap_syntax::SyntaxKind as K;
    if drop_in_assertion_leaf(macro_name).is_none() {
        return false;
    }
    let path = macro_name.strip_prefix("::").unwrap_or(macro_name);
    let Some((root, _)) = path.split_once("::") else {
        return false;
    };
    let (DropInScope::WholeFile, Some(file)) = (scope, node.ancestors().last()) else {
        return true;
    };
    let names = |name: Option<ast::Name>| {
        name.is_some_and(|name| name.text().trim_start_matches("r#") == root)
    };
    super::use_rebinds_crate_name(&file, root)
        || file.descendants().any(|node| {
            if let Some(module) = ast::Module::cast(node.clone()) {
                return names(module.name());
            }
            if let Some(krate) = ast::ExternCrate::cast(node.clone()) {
                return names(krate.rename().and_then(|rename| rename.name()));
            }
            ast::MacroCall::can_cast(node.kind())
                && node
                    .parent()
                    .is_some_and(|parent| matches!(parent.kind(), K::SOURCE_FILE | K::ITEM_LIST))
        })
}

pub(crate) struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    pub(crate) fn new(text: &str) -> Self {
        let mut starts = vec![0];
        for (index, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(index + 1);
            }
        }
        Self { starts }
    }

    pub(crate) fn line(&self, offset: TextSize) -> usize {
        self.line_from_offset(text_size_to_usize(offset))
    }

    pub(crate) fn line_start(&self, line: usize) -> Option<usize> {
        self.starts.get(line.saturating_sub(1)).copied()
    }

    pub(crate) fn line_for_range_end(&self, offset: TextSize) -> usize {
        self.line_from_offset(text_size_to_usize(offset).saturating_sub(1))
    }

    fn line_from_offset(&self, offset: usize) -> usize {
        match self.starts.binary_search(&offset) {
            Ok(index) => index + 1,
            Err(index) => index.max(1),
        }
    }
}

fn text_size_to_usize(offset: TextSize) -> usize {
    let value: u32 = offset.into();
    value as usize
}

pub(crate) fn slice_text(text: &str, start: TextSize, end: TextSize) -> String {
    let start = text_size_to_usize(start);
    let end = text_size_to_usize(end);
    text.get(start..end).unwrap_or("").to_string()
}

pub(super) fn slice_macro_call_text(text: &str, start: TextSize, end: TextSize) -> String {
    let start = text_size_to_usize(start);
    let mut end = text_size_to_usize(end);
    let bytes = text.as_bytes();
    let mut cursor = end;
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() && bytes[cursor] != b'\n' {
        cursor += 1;
    }
    if bytes.get(cursor) == Some(&b';') {
        end = cursor + 1;
    }
    text.get(start..end).unwrap_or("").trim().to_string()
}

fn owner_changed_nodes(
    functions: crate::analysis::facts::FactSlice<'_, crate::analysis::facts::FunctionFact>,
    ranges: &[TextRange],
) -> Vec<SyntaxNodeFact> {
    let mut nodes = Vec::new();
    for range in ranges {
        let mut owners = functions
            .iter()
            .filter(|function| {
                ranges_overlap(
                    range.start_line,
                    range.end_line,
                    function.start_line,
                    function.end_line,
                )
            })
            .collect::<Vec<_>>();
        owners.sort_by(|left, right| {
            function_span(left)
                .cmp(&function_span(right))
                .then(right.start_line.cmp(&left.start_line))
                .then(left.id.0.cmp(&right.id.0))
        });
        if let Some(function) = owners.first() {
            nodes.push(SyntaxNodeFact {
                file: function.file.clone(),
                kind: if function.source_role.is_evidence_role() {
                    "test_function".to_string()
                } else {
                    "function".to_string()
                },
                start_line: function.start_line,
                end_line: function.end_line,
                text: function.body.to_string(),
                owner: Some(function.id.clone()),
            });
        }
    }
    nodes.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then(left.start_line.cmp(&right.start_line))
            .then(left.end_line.cmp(&right.end_line))
            .then(left.kind.cmp(&right.kind))
            .then(left.owner.cmp(&right.owner))
    });
    nodes.dedup_by(|left, right| {
        left.file == right.file
            && left.start_line == right.start_line
            && left.end_line == right.end_line
            && left.kind == right.kind
            && left.owner == right.owner
    });
    nodes
}

fn ranges_overlap(start1: usize, end1: usize, start2: usize, end2: usize) -> bool {
    start1 <= end2 && start2 <= end1
}

fn function_span(function: &FunctionFact) -> usize {
    function.end_line - function.start_line
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cfg_all_test_tests;

#[cfg(test)]
mod guard_pipeline_debug_tests;

#[cfg(test)]
mod embed_resource_directive_tests;

#[cfg(test)]
mod include_directive_tests;

#[cfg(test)]
mod shadow_fact_equivalence_tests;
