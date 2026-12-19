//! Assertion-local authority for the bounded shared-handle trait observers.
//! This is deliberately not an alias resolver: one local shared handle, one
//! record-literal receiver and a prior direct loop/operator/closure dispatch.
//! Unlocated assertions, deferred/nested execution, intervening uses and unknown
//! field transfer refuse the kind-only exception. Reach remains independent.
use super::super::rust_index::{FunctionSummary, OracleFact, RustIndex, TestSummary};
use crate::analysis::facts::FunctionContainer;
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxKind,
    ast::{self, HasArgList, HasAttrs, HasName},
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

mod scope_end;
pub(in crate::analysis) use scope_end::{
    assertion_observes_scope_end, destructor_credit_established,
};

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}
/// Parsed identifier spellings for the getter-only exclusion view. Preserve
/// short and Unicode names that the observed-token filter omits, and compare
/// raw identifiers by the same nominal spelling as their non-raw form.
fn getter_exclusion_names(node: &ra_ap_syntax::SyntaxNode) -> Vec<String> {
    let text = node.text().to_string();
    let mut names = crate::analysis::extract::extract_identifier_tokens(&text);
    names.extend(node.descendants().filter_map(|node| {
        ast::NameRef::cast(node.clone())
            .map(|name| name.text().to_string())
            .or_else(|| ast::Name::cast(node).map(|name| name.text().to_string()))
            .map(|name| name.trim_start_matches("r#").to_owned())
    }));
    let compact = compact(&text);
    if let Some(short) = compact.rsplit("::").next().filter(|name| !name.is_empty()) {
        names.push(short.to_owned());
        names.push(short.trim_start_matches("r#").to_owned());
    }
    names
}

/// The trait path of an impl without its generic arguments, compacted.
fn impl_trait_text(item: &ast::Impl) -> Option<String> {
    item.trait_()
        .map(|t| compact(&t.syntax().text().to_string()))
        .map(|path| path.split('<').next().unwrap_or(&path).to_string())
}

fn is_drop_trait(name: &str) -> bool {
    name == "Drop" || name.ends_with("::Drop")
}

fn known_builtin_attribute(attr: &ast::Attr) -> bool {
    let text = compact(&attr.syntax().text().to_string());
    let Some(inner) = text.strip_prefix("#[").and_then(|s| s.strip_suffix(']')) else {
        return false;
    };
    let key = inner.split(['(', '=']).next().unwrap_or("");
    if key == "derive" {
        let Some((_, list)) = inner.split_once('(') else {
            return false;
        };
        let Some(list) = list.strip_suffix(')') else {
            return false;
        };
        return list.split(',').all(|name| {
            matches!(
                name,
                "Clone"
                    | "Copy"
                    | "Debug"
                    | "Default"
                    | "Eq"
                    | "Hash"
                    | "Ord"
                    | "PartialEq"
                    | "PartialOrd"
            )
        });
    }
    matches!(
        key,
        "allow"
            | "warn"
            | "deny"
            | "forbid"
            | "expect"
            | "doc"
            | "cfg"
            | "test"
            | "ignore"
            | "should_panic"
            | "repr"
            | "inline"
            | "cold"
            | "must_use"
            | "deprecated"
            | "non_exhaustive"
            | "macro_export"
            | "track_caller"
            | "no_mangle"
            | "export_name"
            | "link"
            | "link_section"
            | "target_feature"
    )
}
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct ImplicitExpansionMemo {
    surface: OnceLock<ExpansionSurface>,
    getter_surface: OnceLock<ExpansionSurface>,
}

/// The immutable source index and its run-owned safety memo travel together.
pub(in crate::analysis) struct ImplicitExpansionContext<'a> {
    index: &'a RustIndex,
    memo: &'a ImplicitExpansionMemo,
}

impl<'a> ImplicitExpansionContext<'a> {
    pub(in crate::analysis) fn new(index: &'a RustIndex, memo: &'a ImplicitExpansionMemo) -> Self {
        Self { index, memo }
    }

    fn admits(&self, receiver: &str, evidence_files: [&Path; 3]) -> bool {
        let surface = self.memo.surface_of(self.index);
        !surface.excluded_receivers.contains(receiver)
            && (surface.bounded
                || (surface.bounded_apart_from_drop
                    && surface.empty_drop_leaves.as_ref().is_some_and(|leaves| {
                        !leaves.is_empty()
                            && evidence_files.iter().all(|file| !leaves.contains(*file))
                    })))
    }

    /// Closed expansion/trait surface for a nominal primitive-field getter.
    /// Keep the existing implicit-observer policy separate; workspace globs
    /// here require the importer-aware closure proof before they are admitted.
    pub(in crate::analysis) fn admits_getter_dispatch(&self, receiver: &str) -> bool {
        self.getter_surface().is_some_and(|surface| {
            surface.bounded
                && !surface.excluded_receivers.contains(
                    receiver
                        .rsplit("::")
                        .next()
                        .unwrap_or(receiver)
                        .trim_start_matches("r#"),
                )
        })
    }

    /// A local observer may be present while workspace expansion is unread.
    /// Known receiver exclusions (aliases, trait/default interception) and
    /// unresolved imports remain separate refusals, never this limitation.
    pub(in crate::analysis) fn getter_expansion_unresolved_only(&self, receiver: &str) -> bool {
        self.getter_surface().is_some_and(|surface| {
            !surface.bounded
                && !surface.excluded_receivers.contains(
                    receiver
                        .rsplit("::")
                        .next()
                        .unwrap_or(receiver)
                        .trim_start_matches("r#"),
                )
        })
    }

    fn getter_surface(&self) -> Option<&ExpansionSurface> {
        if !super::call_identity::closed_method_dispatch_imports(self.index)
            || !self.index.files().iter().all(|(file, _)| {
                ["std", "core"].into_iter().all(|name| {
                    self.index
                        .drop_in_manifests
                        .unbound_standard_root(file, name)
                })
            })
        {
            return None;
        }
        Some(self.memo.getter_surface.get_or_init(|| {
            ExpansionSurface::scan_with_getter_traits(
                self.index
                    .files()
                    .iter()
                    .map(|(path, facts)| (path.as_path(), &*facts.data().source)),
                true,
            )
        }))
    }
}

#[derive(Clone, Debug, Default)]
struct ExpansionSurface {
    bounded: bool,
    /// `bounded` without the workspace-wide refusal of a `Drop` impl, for the
    /// scope-end carrier that admits the owner's own destructor (#10814).
    bounded_apart_from_drop: bool,
    excluded_receivers: HashSet<String>,
    /// `excluded_receivers` without the self type of a `Drop` impl.
    excluded_apart_from_drop: HashSet<String>,
    /// The last self-type segment of every `Drop` impl, one entry per impl.
    drop_impl_types: Vec<String>,
    /// Leaf files whose explicit destructors all have empty bodies. One
    /// unbounded destructor or possible parent module disables this exception.
    empty_drop_leaves: Option<HashSet<PathBuf>>,
    scanned_sources: usize,
}

impl ImplicitExpansionMemo {
    fn surface_of(&self, index: &RustIndex) -> &ExpansionSurface {
        self.surface.get_or_init(|| {
            ExpansionSurface::scan_files(
                index
                    .files()
                    .iter()
                    .map(|(path, facts)| (path.as_path(), &*facts.data().source)),
            )
        })
    }

    pub(in crate::analysis) fn admits(&self, index: &RustIndex, receiver: &str) -> bool {
        let surface = self.surface_of(index);
        surface.bounded
            && !surface
                .excluded_receivers
                .contains(receiver.rsplit("::").next().unwrap_or(receiver))
    }
}

impl ImplicitExpansionMemo {
    /// Whether the one `Drop` impl of `receiver` may be read as the owner of a
    /// scope-end carrier: the same bounded surface `admits` demands, except
    /// that exactly this type has exactly one `Drop` impl. A second impl for
    /// the type, an alias or `use` naming it, an item macro or a renamed `Drop`
    /// import still refuses (#10814).
    pub(in crate::analysis) fn admits_drop_owner(&self, index: &RustIndex, receiver: &str) -> bool {
        let surface = self.surface_of(index);
        let receiver = receiver.rsplit("::").next().unwrap_or(receiver);
        surface.bounded_apart_from_drop
            && !surface.excluded_apart_from_drop.contains(receiver)
            && surface
                .drop_impl_types
                .iter()
                .filter(|owner| *owner == receiver)
                .count()
                == 1
    }
}

/// A bool result may pass through Clone only after shared expansion/impl
/// authority excludes interception. Local globs are admitted solely after the
/// importer-aware workspace import check; the original observer policy stays
/// unchanged. An unrelated standard Drop cannot change primitive bool Clone.
pub(super) fn standard_bool_clone_view(index: &RustIndex) -> bool {
    // Manifest authority may change independently of immutable source memos.
    if !super::call_identity::closed_method_dispatch_imports(index)
        || !index.files().iter().all(|(file, _)| {
            ["std", "core"]
                .into_iter()
                .all(|name| index.drop_in_manifests.unbound_standard_root(file, name))
        })
    {
        return false;
    }
    *index.call_identity_memos.bool_clone_view.get_or_init(|| {
        if super::owner_pin::projected_standard_roots_shadowed(index)
            || ["Clone", "Iterator", "Add", "Drop"]
                .into_iter()
                .any(|name| super::owner_pin::wrapper_may_be_rebound(name, index))
        {
            return false;
        }
        let surface = ExpansionSurface::scan_with_workspace_globs(
            index
                .files()
                .iter()
                .map(|(path, facts)| (path.as_path(), &*facts.data().source)),
            true,
        );
        surface.bounded_apart_from_drop && !surface.excluded_apart_from_drop.contains("bool")
    })
}

impl ExpansionSurface {
    #[cfg(test)]
    fn scan<S: AsRef<str>>(sources: impl IntoIterator<Item = S>) -> Self {
        Self::scan_files(
            sources
                .into_iter()
                .map(|source| (Path::new("fixture.rs"), source)),
        )
    }

    fn scan_files<'a, S: AsRef<str>>(sources: impl IntoIterator<Item = (&'a Path, S)>) -> Self {
        Self::scan_with_workspace_globs(sources, false)
    }

    fn scan_with_workspace_globs<'a, S: AsRef<str>>(
        sources: impl IntoIterator<Item = (&'a Path, S)>,
        workspace_globs_verified: bool,
    ) -> Self {
        Self::scan_with_trait_policy(sources, workspace_globs_verified, false)
    }

    fn scan_with_getter_traits<'a, S: AsRef<str>>(
        sources: impl IntoIterator<Item = (&'a Path, S)>,
        workspace_globs_verified: bool,
    ) -> Self {
        Self::scan_with_trait_policy(sources, workspace_globs_verified, true)
    }

    fn scan_with_trait_policy<'a, S: AsRef<str>>(
        sources: impl IntoIterator<Item = (&'a Path, S)>,
        workspace_globs_verified: bool,
        getter_trait_closure: bool,
    ) -> Self {
        const BUILTIN_MACROS: &[&str] = &[
            "assert",
            "assert_eq",
            "assert_ne",
            "debug_assert",
            "debug_assert_eq",
            "debug_assert_ne",
            "format",
            "format_args",
            "vec",
            "matches",
            "panic",
            "unreachable",
            "todo",
            "unimplemented",
            "stringify",
            "concat",
            "env",
            "option_env",
            "include_str",
            "include_bytes",
            "file",
            "line",
            "column",
            "module_path",
        ];
        const BUILTIN_DERIVES: &[&str] = &[
            "Clone",
            "Copy",
            "Debug",
            "Default",
            "Eq",
            "Hash",
            "Ord",
            "PartialEq",
            "PartialOrd",
        ];
        const DISPATCH_TRAITS: &[&str] = &[
            "Iterator",
            "std::iter::Iterator",
            "core::iter::Iterator",
            "Add",
            "std::ops::Add",
            "core::ops::Add",
        ];
        let mut surface = Self {
            bounded: true,
            bounded_apart_from_drop: true,
            empty_drop_leaves: Some(HashSet::new()),
            ..Self::default()
        };
        for (path, source) in sources {
            let source = source.as_ref();
            surface.scanned_sources += 1;
            let Some(parse) = parse_clean_source_file(source) else {
                surface.bounded = false;
                surface.bounded_apart_from_drop = false;
                continue;
            };
            let tree = parse.tree();
            // Store only receiver-independent names, never source copies or syntax trees.
            for node in tree.syntax().descendants() {
                if let Some(alias) = ast::TypeAlias::cast(node.clone())
                    && let Some(ty) = alias.ty()
                {
                    if getter_trait_closure {
                        surface.exclude_all(getter_exclusion_names(ty.syntax()));
                    } else {
                        surface.exclude_all(
                            compact(&ty.syntax().text().to_string())
                                .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                                .filter(|name| !name.is_empty())
                                .map(str::to_owned),
                        );
                    }
                }
                if let Some(use_tree) = ast::UseTree::cast(node.clone()) {
                    if getter_trait_closure {
                        surface.exclude_all(getter_exclusion_names(use_tree.syntax()));
                    } else {
                        surface.exclude_all(
                            compact(&use_tree.syntax().text().to_string())
                                .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                                .filter(|name| !name.is_empty())
                                .map(str::to_owned),
                        );
                    }
                }
                if let Some(item) = ast::Impl::cast(node) {
                    // Standard traits can supply unindexed default methods.
                    // For getter identity every participating nominal type is
                    // excluded, including trait arguments: From<Id> for u8
                    // induces an Into method on Id, not only on u8. The older
                    // implicit-observer and Clone views retain their policy.
                    if getter_trait_closure && item.trait_().is_some() {
                        surface.exclude_all(
                            [item.trait_(), item.self_ty()]
                                .into_iter()
                                .flatten()
                                .flat_map(|ty| getter_exclusion_names(ty.syntax())),
                        );
                    }
                    let trait_text = impl_trait_text(&item);
                    if trait_text
                        .as_deref()
                        .is_some_and(|name| !DISPATCH_TRAITS.contains(&name))
                        && let Some(ty) = item.self_ty()
                    {
                        let receiver = compact(&ty.syntax().text().to_string())
                            .rsplit("::")
                            .next()
                            .unwrap_or("")
                            .to_owned();
                        if trait_text.as_deref().is_some_and(is_drop_trait) {
                            surface.drop_impl_types.push(receiver.clone());
                            surface.excluded_receivers.insert(receiver);
                        } else {
                            surface.exclude_all([receiver]);
                        }
                    }
                }
            }
            let bounded = !tree.syntax().descendants().any(|node| {
            ast::Module::cast(node.clone())
                .and_then(|module| module.name())
                .is_some_and(|name| matches!(name.text(), "std" | "core"))
                || ast::UseTree::cast(node.clone())
                    .and_then(|use_tree| use_tree.rename())
                    .and_then(|rename| rename.name())
                    .is_some_and(|name| matches!(name.text(), "std" | "core"))
                || ast::UseTree::cast(node.clone()).is_some_and(|use_tree| {
                    use_tree.use_tree_list().is_none()
                        && use_tree.rename().is_none()
                        && use_tree.path().is_some_and(|path| {
                            matches!(
                                compact(&path.syntax().text().to_string())
                                    .rsplit("::")
                                    .next()
                                    .unwrap_or(""),
                                "std" | "core"
                            )
                        })
                })
                || ast::ExternCrate::cast(node.clone())
                    .and_then(|krate| krate.rename())
                    .and_then(|rename| rename.name())
                    .is_some_and(|name| matches!(name.text(), "std" | "core"))
        })
            // A `macro_rules!` definition expands only where it is invoked,
            // and every invocation must pass the call check below, so an
            // unused or non-builtin-named definition proves nothing hidden
            // (#9407). One spelled like an allowlisted macro may shadow it
            // at every invocation the call check trusts, so it still refuses.
            && !tree
            .syntax()
            .descendants()
            .filter_map(ast::MacroRules::cast)
            .any(|rules| {
                rules
                    .name()
                    .is_none_or(|name| {
                        // `macro_rules! r#vec` defines `vec!` as well.
                        let text = name.text().to_string();
                        BUILTIN_MACROS.contains(&text.strip_prefix("r#").unwrap_or(&text))
                    })
            })
            // Preserve the Drop veto through renamed imports. Compacting a
            // whole use item joins `Drop as Alias`, hiding the Drop token.
            && !tree.syntax().descendants().filter_map(ast::UseTree::cast).any(|item| {
                item.path().is_some_and(|path| {
                    compact(&path.syntax().text().to_string()).rsplit("::").next() == Some("Drop")
                })
            })
            && tree
                .syntax()
                .descendants()
                .filter_map(ast::MacroCall::cast)
                .all(|call| {
                    call.path().is_some_and(|path| {
                        let path_text = path.syntax().text().to_string();
                        let path_text = path_text.trim();
                        !path_text.contains("::") && BUILTIN_MACROS.contains(&path_text)
                    }) && call
                        .token_tree()
                        .is_none_or(|tokens| !nests_unlisted_invocation(&tokens, BUILTIN_MACROS))
                })
            // An imported macro can shadow a prelude macro. Existing observers
            // refuse wildcard imports; the Clone view admits them only after
            // importer-aware workspace proof. Trusted names remain constrained.
            && tree
                .syntax()
                .descendants()
                .filter_map(ast::Use::cast)
                .all(|item| {
                    let use_text = compact(&item.syntax().text().to_string());
                    let canonical_iterator_import = matches!(
                        use_text.as_str(),
                        "usestd::iter::Iterator;" | "usecore::iter::Iterator;"
                    );
                    let canonical_add_import = matches!(
                        use_text.as_str(),
                        "usestd::ops::Add;" | "usecore::ops::Add;"
                    );
                    let canonical_clone_import = workspace_globs_verified && matches!(
                        use_text.as_str(),
                        "usestd::clone::Clone;" | "usecore::clone::Clone;"
                    );
                    (workspace_globs_verified || !use_text.contains('*'))
                        && use_text
                            .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                            .all(|name| {
                                !BUILTIN_MACROS.contains(&name)
                                    && (!BUILTIN_DERIVES.contains(&name)
                                        || (name == "Clone" && canonical_clone_import))
                                    && name != "Drop"
                                    && (name != "Iterator" || canonical_iterator_import)
                                    && (name != "Add" || canonical_add_import)
                            })
                })
            && tree
                .syntax()
                .descendants()
                .filter_map(ast::Attr::cast)
                .all(|attr| known_builtin_attribute(&attr) || top_level_module_macro_use(&attr));
            // A `Drop` impl makes the general bounded proof unknown, since a
            // destructor runs when the consumed receiver leaves scope and may
            // write the same sink. Only the scope-end carrier admits one.
            let mut drops = tree
                .syntax()
                .descendants()
                .filter_map(ast::Impl::cast)
                .filter(|item| impl_trait_text(item).as_deref().is_some_and(is_drop_trait))
                .peekable();
            let has_drop_impl = drops.peek().is_some();
            if has_drop_impl && let Some(leaves) = &mut surface.empty_drop_leaves {
                if drops.all(|item| empty_drop_body(&item))
                    && !tree
                        .syntax()
                        .descendants()
                        .filter_map(ast::Module::cast)
                        .any(|module| module.item_list().is_none())
                {
                    leaves.insert(path.to_path_buf());
                } else {
                    surface.empty_drop_leaves = None;
                }
            }
            surface.bounded &= bounded && !has_drop_impl;
            surface.bounded_apart_from_drop &= bounded;
        }
        surface
    }

    fn exclude_all(&mut self, names: impl IntoIterator<Item = String>) {
        for name in names {
            self.excluded_apart_from_drop.insert(name.clone());
            self.excluded_receivers.insert(name);
        }
    }
}
/// Whether a macro's unparsed arguments spell another invocation
/// (`assert!(hidden!())`) whose name is not in `allowed` or is path
/// qualified. The arguments are a token tree, so the call check cannot see
/// such an invocation as a node; it expands as surely as a top-level one.
fn nests_unlisted_invocation(tokens: &ast::TokenTree, allowed: &[&str]) -> bool {
    let significant: Vec<_> = tokens
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let kind = |at: usize| significant.get(at).map(|token| token.kind());
    significant.iter().enumerate().any(|(at, name)| {
        // Only an identifier names a macro: `!(a && b)` after `(`, `,` or
        // `&&` is logical negation, not an invocation.
        if name.kind() != SyntaxKind::IDENT
            || kind(at + 1) != Some(SyntaxKind::BANG)
            || !matches!(
                kind(at + 2),
                Some(SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY)
            )
        {
            return false;
        }
        // `a::b!(..)` is never an allowlisted invocation. A lone `:` is a
        // field or type separator (`V { xs: vec![1] }`), not a path.
        let qualified = at
            .checked_sub(1)
            .is_some_and(|before| kind(before) == Some(SyntaxKind::COLON2))
            || at.checked_sub(2).is_some_and(|before| {
                kind(before) == Some(SyntaxKind::COLON)
                    && kind(before + 1) == Some(SyntaxKind::COLON)
            });
        qualified || !allowed.contains(&name.text())
    })
}

/// `#[macro_use]` on a `mod` item at a file's top level only widens where
/// that module's `macro_rules!` names are visible. Those definitions are
/// scanned like any other, so it adds nothing the scan cannot see (#9407).
/// On `extern crate` it imports another crate's macros, which the scan never
/// reads, so it still refuses there.
fn top_level_module_macro_use(attr: &ast::Attr) -> bool {
    compact(&attr.syntax().text().to_string()) == "#[macro_use]"
        && attr
            .syntax()
            .parent()
            .and_then(ast::Module::cast)
            .and_then(|module| module.syntax().parent())
            .is_some_and(|parent| ast::SourceFile::can_cast(parent.kind()))
}

/// Only an explicit, empty destructor on a bare type can be discounted.
fn empty_drop_body(item: &ast::Impl) -> bool {
    let Some(ast::Type::PathType(ty)) = item.self_ty() else {
        return false;
    };
    let Some(path) = ty.path() else { return false };
    if path
        .as_single_name_ref()
        .is_none_or(|name| name.syntax().text() != path.syntax().text())
    {
        return false;
    }
    let Some(list) = item.assoc_item_list() else {
        return false;
    };
    let mut items = list.assoc_items();
    let Some(ast::AssocItem::Fn(method)) = items.next() else {
        return false;
    };
    items.next().is_none()
        && method.name().is_some_and(|name| name.text() == "drop")
        && method
            .body()
            .and_then(|body| body.stmt_list())
            .is_some_and(|body| body.statements().next().is_none() && body.tail_expr().is_none())
}

fn name(expr: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expr else {
        return None;
    };
    let text = path.syntax().text().to_string();
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .then_some(text)
}
fn mentions(node: &ra_ap_syntax::SyntaxNode, binding: &str) -> bool {
    node.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .any(|t| {
            t.kind() == SyntaxKind::IDENT
                && (t.text() == binding || t.text().strip_prefix("r#") == Some(binding))
        })
}
fn single_self_field_use(function: &FunctionSummary, field: &str) -> bool {
    let Some(parse) = parse_clean_source_file(&function.body) else {
        return false;
    };
    let tree = parse.tree();
    // Macro arguments are token trees, so PathExpr traversal cannot account
    // for hidden reads or writes through `self`.
    if tree
        .syntax()
        .descendants()
        .any(|node| ast::MacroCall::can_cast(node.kind()))
    {
        return false;
    }
    let uses: Vec<_> = tree
        .syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .filter(|p| p.syntax().text() == "self")
        .collect();
    let mut target_uses = 0;
    for receiver in uses {
        let Some(read) = receiver.syntax().parent().and_then(ast::FieldExpr::cast) else {
            return false;
        };
        if read.name_ref().is_some_and(|n| n.text() == field) {
            target_uses += 1;
        }
    }
    target_uses == 1
}
fn single_parameter_use(function: &FunctionSummary, parameter: &str) -> bool {
    let Some(parse) = parse_clean_source_file(&function.body) else {
        return false;
    };
    let tree = parse.tree();
    // Do not grant an assertion based on an incomplete view of macro tokens.
    if tree
        .syntax()
        .descendants()
        .any(|node| ast::MacroCall::can_cast(node.kind()))
    {
        return false;
    }
    tree.syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .filter(|p| p.syntax().text() == parameter)
        .count()
        == 1
        && !tree
            .syntax()
            .descendants()
            .filter_map(ast::LetStmt::cast)
            .any(|s| s.pat().is_some_and(|p| mentions(p.syntax(), parameter)))
}

fn shared_field(
    dispatch: &FunctionSummary,
    owner: &FunctionSummary,
    expression: &str,
) -> Option<String> {
    let root = expression.split('.').next()?;
    if dispatch.id == owner.id {
        let field = expression.strip_prefix("self.")?.split('.').next()?;
        return single_self_field_use(dispatch, field).then(|| field.to_string());
    }
    // Only a direct, one-argument transfer into the changed owner's sole
    // parameter is established. Longer reverse paths stay unknown.
    if super::activation::signature_parameters(owner) != [root]
        || !single_parameter_use(owner, root)
    {
        return None;
    }
    let parse = parse_clean_source_file(&dispatch.body)?;
    let calls: Vec<_> = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| {
            call.expr()
                .is_some_and(|e| name(&e).as_deref() == Some(owner.name.as_str()))
        })
        .collect();
    if calls.len() != 1
        || calls[0]
            .syntax()
            .ancestors()
            .skip(1)
            .any(|node| matches!(node.kind(), SyntaxKind::CLOSURE_EXPR | SyntaxKind::IF_EXPR))
        || calls[0]
            .syntax()
            .ancestors()
            .filter(|node| ast::BlockExpr::can_cast(node.kind()))
            .count()
            != 1
    {
        return None;
    }
    let args: Vec<_> = calls[0].arg_list()?.args().collect();
    let [ast::Expr::RefExpr(reference)] = args.as_slice() else {
        return None;
    };
    let ast::Expr::FieldExpr(field) = reference.expr()? else {
        return None;
    };
    let field_name = field.name_ref()?.text().to_string();
    (name(&field.expr()?).as_deref() == Some("self")
        && single_self_field_use(dispatch, &field_name))
    .then_some(field_name)
}
fn standard_handles(tree: &ra_ap_syntax::SourceFile) -> bool {
    standard_handles_with_required(tree, &["Rc"])
}

/// Shared lexical standard-handle binding proof. Consumers choose which
/// explicit imports are mandatory without changing the Rc observer contract.
pub(super) fn standard_handles_with_required(
    tree: &ra_ap_syntax::SourceFile,
    required: &[&str],
) -> bool {
    const HANDLES: &[&str] = &["Rc", "Cell", "RefCell", "Vec"];
    // A same-spelled local type or type alias defeats the lexical std form.
    if tree.syntax().descendants().any(|node| {
        let declared = ast::Struct::cast(node.clone())
            .and_then(|s| s.name())
            .or_else(|| ast::Enum::cast(node.clone()).and_then(|s| s.name()))
            .or_else(|| ast::TypeAlias::cast(node).and_then(|s| s.name()));
        declared.is_some_and(|name| HANDLES.contains(&name.text()))
    }) {
        return false;
    }
    let imports: Vec<_> = tree
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|u| u.use_tree_list().is_none())
        .collect();
    ["Rc", "Cell", "RefCell", "Vec"].into_iter().all(|handle| {
        let named: Vec<_> = imports
            .iter()
            .filter(|u| {
                u.path().is_some_and(|p| {
                    p.syntax().text().to_string().rsplit("::").next() == Some(handle)
                }) || u
                    .rename()
                    .is_some_and(|r| r.syntax().text().to_string().trim_end().ends_with(handle))
            })
            .collect();
        if named.is_empty() {
            return !required.contains(&handle);
        }
        if named.len() != 1 || named[0].rename().is_some() {
            return false;
        }
        let mut paths: Vec<_> = named[0]
            .syntax()
            .ancestors()
            .filter_map(ast::UseTree::cast)
            .filter_map(|u| u.path())
            .map(|p| compact(&p.syntax().text().to_string()))
            .collect();
        paths.reverse();
        let expected = if handle == "Rc" {
            "std::rc::Rc"
        } else if handle == "Cell" {
            "std::cell::Cell"
        } else if handle == "RefCell" {
            "std::cell::RefCell"
        } else {
            "std::vec::Vec"
        };
        paths.join("::") == expected
    })
}

fn observer_local(assertion: &ast::MacroCall, source: &str) -> Option<(String, String)> {
    if assertion.path()?.syntax().text() != "assert_eq" {
        return None;
    }
    let args_source = format!(
        "fn __ripr_arguments() {{ let _ = {}; }}",
        assertion.token_tree()?.syntax().text()
    );
    let parse = parse_clean_source_file(&args_source)?;
    let tuple = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::TupleExpr::cast)?;
    let args: Vec<_> = tuple.fields().collect();
    let [
        ast::Expr::RecordExpr(actual),
        ast::Expr::RecordExpr(expected),
    ] = args.as_slice()
    else {
        return None;
    };
    let wrapper = compact(&actual.path()?.syntax().text().to_string());
    if compact(&expected.path()?.syntax().text().to_string()) != wrapper {
        return None;
    }
    if actual.record_expr_field_list()?.spread().is_some()
        || expected.record_expr_field_list()?.spread().is_some()
    {
        return None;
    }
    let actual_fields: Vec<_> = actual.record_expr_field_list()?.fields().collect();
    let expected_fields: Vec<_> = expected.record_expr_field_list()?.fields().collect();
    let [actual_field] = actual_fields.as_slice() else {
        return None;
    };
    let [expected_field] = expected_fields.as_slice() else {
        return None;
    };
    if actual_field.field_name()?.text() != expected_field.field_name()?.text() {
        return None;
    }
    let local = actual_field.expr().and_then(|e| name(&e)).or_else(|| {
        actual_field
            .expr()
            .is_none()
            .then(|| actual_field.field_name().map(|n| n.text().to_string()))
            .flatten()
    })?;
    if expected_field
        .expr()
        .is_some_and(|e| mentions(e.syntax(), &local))
    {
        return None;
    }
    // Only a one-field, explicitly derived equality wrapper in this source
    // file is supported; custom equality and unknown containers refuse.
    let definitions = parse_clean_source_file(source)?;
    if !standard_handles(&definitions.tree()) {
        return None;
    }
    let structs: Vec<_> = definitions
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Struct::cast)
        .filter(|s| s.name().is_some_and(|n| n.text() == wrapper))
        .collect();
    let [definition] = structs.as_slice() else {
        return None;
    };
    if !definition.attrs().any(|a| {
        a.path().is_some_and(|p| p.syntax().text() == "derive")
            && a.syntax()
                .descendants_with_tokens()
                .filter_map(|e| e.into_token())
                .any(|t| t.kind() == SyntaxKind::IDENT && t.text() == "PartialEq")
    }) {
        return None;
    }
    let ast::FieldList::RecordFieldList(fields) = definition.field_list()? else {
        return None;
    };
    let fields: Vec<_> = fields.fields().collect();
    let [field] = fields.as_slice() else {
        return None;
    };
    if field.name()?.text() != actual_field.field_name()?.text() {
        return None;
    }
    let ty = compact(&field.ty()?.syntax().text().to_string());
    if !(ty.starts_with("Rc<Cell<") || ty.starts_with("Rc<RefCell<Vec<")) {
        return None;
    }
    let expected_value = compact(&expected_field.expr()?.syntax().text().to_string());
    Some((local, expected_value))
}
fn dispatch_statement(statement: &ast::Stmt, receiver: &str, method: &str) -> bool {
    let text = compact(&statement.syntax().text().to_string());
    match method {
        "next" => {
            text == format!("for_in{receiver}{{}}")
                || text == format!("{receiver}.for_each(|_|{{}});")
                || text == format!("while{receiver}.next().is_some(){{}}")
        }
        "add" => text == format!("let_={receiver}+();"),
        _ => false,
    }
}

fn local_dispatch_type(
    source: &str,
    self_ty: &str,
    expansion: &ImplicitExpansionContext<'_>,
    evidence_files: [&Path; 3],
) -> bool {
    // Keep the bounded observer proof inside source forms whose expansions
    // cannot add hidden Drop implementations.
    plain_receiver_type(source, self_ty, |ty| expansion.admits(ty, evidence_files))
}

/// The receiver type is one attribute-free struct of the source file that no
/// alias or import renames, and no item macro can have added an impl to.
/// `admitted` is the workspace-wide expansion refusal the caller applies.
fn plain_receiver_type(source: &str, self_ty: &str, admitted: impl Fn(&str) -> bool) -> bool {
    if self_ty.is_empty()
        || !self_ty
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return false;
    }
    if !admitted(self_ty) {
        return false;
    }
    let Some(parse) = parse_clean_source_file(source) else {
        return false;
    };
    let tree = parse.tree();
    // An item macro can emit a trait impl (including Drop) without producing
    // an `ast::Impl` in the unexpanded tree. Refuse module-level invocations.
    if tree
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .any(|call| {
            !call
                .syntax()
                .ancestors()
                .any(|node| ast::Fn::can_cast(node.kind()))
        })
    {
        return false;
    }
    // A destructor runs when the consumed receiver leaves scope and may write
    // the same sink after the observed dispatch. Its spelling may be
    // qualified, so any same-file Drop impl makes this bounded proof unknown.
    let receiver_types: Vec<_> = tree
        .syntax()
        .descendants()
        .filter_map(ast::Struct::cast)
        .filter(|s| s.name().is_some_and(|n| n.text() == self_ty))
        .collect();
    receiver_types.len() == 1
        && receiver_types[0].attrs().next().is_none()
        && !tree.syntax().descendants().any(|node| {
            ast::TypeAlias::cast(node.clone())
                .is_some_and(|a| a.name().is_some_and(|n| n.text() == self_ty))
                || ast::UseTree::cast(node).is_some_and(|u| {
                    u.rename().is_some()
                        || u.path().is_some_and(|p| {
                            p.syntax().text().to_string().rsplit("::").next() == Some(self_ty)
                        })
                })
        })
}

/// The test's own function and the assertion the authority is asked about:
/// one top-level `assert_eq!` on a wrapper of the shared handle, with every
/// top-level statement before it.
struct AssertionSite {
    visible: Vec<ast::Stmt>,
    observed_local: String,
    expected_value: String,
}

fn assertion_site(
    test: &TestSummary,
    assertion: &OracleFact,
    source: &str,
) -> Option<AssertionSite> {
    let parse = parse_clean_source_file(&test.body)?;
    let tree = parse.tree();
    let function = tree.syntax().children().find_map(ast::Fn::cast)?;
    let statements = function.body().and_then(|b| b.stmt_list())?;
    let relative_line = assertion.line.checked_sub(test.start_line)?;
    let calls: Vec<_> = tree
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| {
            let at = usize::from(call.syntax().text_range().start());
            test.body
                .get(..at)
                .is_some_and(|p| p.matches('\n').count() == relative_line)
        })
        .collect();
    let [call] = calls.as_slice() else {
        return None;
    };
    let (observed_local, expected_value) = observer_local(call, source)?;
    let visible: Vec<_> = statements
        .statements()
        .take_while(|s| s.syntax().text_range().end() <= call.syntax().text_range().start())
        .collect();
    // The assertion must be a top-level statement, not a deferred closure,
    // nested function or condition whose execution/order is unestablished.
    if !statements.statements().any(|s| matches!(s,
        ast::Stmt::ExprStmt(ref e) if matches!(e.expr(), Some(ast::Expr::MacroExpr(ref m)) if m.macro_call().is_some_and(|c| c.syntax() == call.syntax())))) { return None; }
    Some(AssertionSite {
        visible,
        observed_local,
        expected_value,
    })
}

/// The local handle a guard literal clones into `field`: `Guard { field:
/// handle.clone() }` with only literal other fields. `None` for any other
/// initializer, a spread or a different type.
fn guard_literal_handle(initializer: &ast::Expr, self_ty: &str, field: &str) -> Option<String> {
    let ast::Expr::RecordExpr(record) = initializer else {
        return None;
    };
    if record
        .path()
        .is_none_or(|p| compact(&p.syntax().text().to_string()) != compact(self_ty))
    {
        return None;
    }
    // The existing receiver/trait resolver is still required by the caller;
    // here we bind the exact literal instance's written field.
    let fields = record.record_expr_field_list()?;
    if fields.spread().is_some()
        || fields.fields().any(|f| {
            f.field_name().is_none_or(|name| name.text() != field)
                && !matches!(f.expr(), Some(ast::Expr::Literal(_)))
        })
    {
        return None;
    }
    let shared = fields
        .fields()
        .find(|f| f.field_name().is_some_and(|n| n.text() == field))?;
    let Some(ast::Expr::MethodCallExpr(clone)) = shared.expr() else {
        return None;
    };
    if clone.name_ref().is_none_or(|n| n.text() != "clone")
        || clone.arg_list().is_none_or(|a| a.args().next().is_some())
    {
        return None;
    }
    clone.receiver().and_then(|e| name(&e))
}

/// Whether the handle `local` is introduced exactly once in `before`, from a
/// fresh constructor whose literal state differs from the one the changed
/// `expression` writes, and the assertion expects exactly that write.
/// `before` are the statements before the guard's scope, so the guard's own
/// clone of the handle is not among them.
fn handle_is_fresh_and_pinned(
    before: &[ast::Stmt],
    local: &str,
    expression: &str,
    expected_value: &str,
) -> bool {
    let introductions: Vec<_> = before
        .iter()
        .filter(|s| mentions(s.syntax(), local))
        .collect();
    if introductions.len() != 1 {
        return false;
    }
    let ast::Stmt::LetStmt(introduction) = introductions[0] else {
        return false;
    };
    if introduction
        .pat()
        .is_none_or(|p| compact(&p.syntax().text().to_string()) != local)
    {
        return false;
    }
    let Some(initializer) = introduction.initializer() else {
        return false;
    };
    let init = compact(&initializer.syntax().text().to_string());
    let Some(value_parse) =
        parse_clean_source_file(&format!("fn __ripr_value() {{ let _ = {expression}; }}"))
    else {
        return false;
    };
    let Some(write) = value_parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)
        .and_then(|s| s.initializer())
    else {
        return false;
    };
    let ast::Expr::MethodCallExpr(write) = write else {
        return false;
    };
    let Some(arguments) = write.arg_list() else {
        return false;
    };
    let arguments: Vec<_> = arguments.args().collect();
    let [ast::Expr::Literal(value)] = arguments.as_slice() else {
        return false;
    };
    let value = compact(&value.syntax().text().to_string());
    let expected = match write.name_ref().map(|n| n.text().to_string()).as_deref() {
        Some("set") => format!("Rc::new(Cell::new({value}))"),
        Some("push") => format!("Rc::new(RefCell::new(vec![{value}]))"),
        _ => return false,
    };
    if expected_value != expected {
        return false;
    }
    // The exact constructors and literal/empty initial states exclude
    // initializer transformations and computed expected values.
    let initial_state = init
        .strip_prefix("Rc::new(Cell::new(")
        .and_then(|s| s.strip_suffix("))"));
    // Compared as numbers: `01` or a suffixed `1usize` spell the state the
    // write stores, so a string difference is not a difference.
    let digits = |text: &str| {
        (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse::<u128>().ok())
            .flatten()
    };
    let initial_cell = initial_state
        .is_some_and(|s| matches!((digits(s), digits(&value)), (Some(a), Some(b)) if a != b));
    let initial_vec =
        init == "Rc::new(RefCell::new(Vec::new()))" || init == "Rc::new(RefCell::new(vec![]))";
    initial_cell || initial_vec
}

pub(super) fn assertion_observes_dispatch(
    dispatch: &FunctionSummary,
    owner: &FunctionSummary,
    expression: &str,
    test: &TestSummary,
    assertion: &OracleFact,
    source: &str,
    expansion: &ImplicitExpansionContext<'_>,
) -> bool {
    let FunctionContainer::TraitImpl { self_ty, .. } = &dispatch.item.container else {
        return false;
    };
    if !local_dispatch_type(
        source,
        self_ty,
        expansion,
        [&dispatch.file, &owner.file, &test.file],
    ) {
        return false;
    }
    let Some(field) = shared_field(dispatch, owner, expression) else {
        return false;
    };
    let Some(site) = assertion_site(test, assertion, source) else {
        return false;
    };
    let visible = &site.visible;
    for (at, statement) in visible.iter().enumerate() {
        let ast::Stmt::LetStmt(binding) = statement else {
            continue;
        };
        let Some(ast::Pat::IdentPat(pattern)) = binding.pat() else {
            continue;
        };
        let Some(receiver) = pattern.name().map(|n| n.text().to_string()) else {
            continue;
        };
        let Some(initializer) = binding.initializer() else {
            continue;
        };
        let Some(local) = guard_literal_handle(&initializer, self_ty, &field) else {
            continue;
        };
        if site.observed_local != local {
            continue;
        }
        // Exactly one local introduction and no intervening alias, mutation,
        // replacement or opaque use of either handle is admitted.
        if visible[..at]
            .iter()
            .any(|s| mentions(s.syntax(), &receiver))
        {
            continue;
        }
        if !handle_is_fresh_and_pinned(&visible[..at], &local, expression, &site.expected_value) {
            continue;
        }
        let mut dispatched = false;
        let mut defeated = false;
        for next in &visible[at + 1..] {
            if mentions(next.syntax(), &local) {
                defeated = true;
                break;
            }
            if mentions(next.syntax(), &receiver) {
                if !dispatched && dispatch_statement(next, &receiver, &dispatch.name) {
                    dispatched = true;
                } else {
                    defeated = true;
                    break;
                }
            }
        }
        if dispatched && !defeated {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
