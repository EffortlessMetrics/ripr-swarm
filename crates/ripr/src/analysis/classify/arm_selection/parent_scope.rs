//! Scope-aware import facts for a bare test input (#19659).
//!
//! `pick(Beta)` reads as the scrutinee's variant `Kind::Beta` unless a constant
//! of that name is in scope. A test module's `use super::*` brings in whatever
//! the module `super` names has in scope, so a constant imported there
//! (`use consts::Beta;`) shadows the variant. Two facts are built once per test
//! file:
//!
//! - the `use` items of the module a file-root `use super::*` names, found
//!   only when the workspace index proves the file is mounted by a resolved
//!   module edge (`#[path]` included) and the scope holding that declaration
//!   is read (an inline declaring module's own items, not the file root), or,
//!   when an inline declaring module records no provenance edge, when exactly
//!   one indexed inline declaration's file layout names the test file, or, for
//!   a test module inline in the owner's file, the module enclosing the
//!   innermost `mod` that holds the glob;
//! - every `use` item with the line range of its enclosing module or block, so
//!   an import counts as "imports it as a variant" only when its scope holds the
//!   test (`mod m { use demo::Kind::*; }` beside the test does not).
//!
//! A parent that cannot be established leaves today's reading unchanged.

use super::{UsePath, flattened_use_paths};
use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasName};

/// One `use` item: its flattened paths and the 1-based inclusive line range
/// of the module or block holding it (`None` at the file root).
#[derive(Clone, Debug)]
pub(super) struct ScopedUse {
    paths: Vec<UsePath>,
    scope: Option<(usize, usize)>,
}

/// The module a test module's inline `use super::*` names: the line range of
/// the module holding the glob and the `use` items of its parent module.
#[derive(Clone, Debug)]
struct InlineParent {
    range: (usize, usize),
    parent: ParentModule,
}

/// A module's own name-binding items: its `use` items and the names of the
/// `const`/`static` items it declares.
#[derive(Clone, Debug, Default)]
pub(super) struct ParentModule {
    uses: Vec<UsePath>,
    consts: Vec<String>,
    /// The names of the modules it declares (`mod std;` rebinds `std`).
    modules: Vec<String>,
}

/// One out-of-line module declaration and the scopes that contain it.
#[derive(Clone, Debug)]
pub(super) struct MountedDeclaration {
    /// The declared module's name, without a raw-identifier prefix.
    pub(super) name: String,
    /// 1-based line where the item starts (attributes included).
    line: usize,
    /// Declaring scopes, immediate parent first and the file root last;
    /// empty when the item sits in a block, whose scope is not a module's.
    pub(super) scopes: Vec<ParentModule>,
    /// Inline modules enclosing the declaration, outermost first.
    pub(super) inline_names: Vec<String>,
    /// The `#[path = "..."]` literal on the declaration, when present.
    pub(super) path_literal: Option<String>,
    /// The `#[path]` of each enclosing inline module, in `inline_names`
    /// order: rustc resolves the declaration from that directory instead of
    /// one named after the module.
    pub(super) inline_paths: Vec<Option<String>>,
    /// A `#[path]` on the declaration or an enclosing inline module holds a
    /// string that is not read (an escape): where the file is mounted from
    /// is then unknown, and the default layout is not assumed.
    pub(super) path_unread: bool,
}

/// What one attribute says about where an out-of-line module's file is.
enum PathAttribute {
    Absent,
    Literal(String),
    Unread,
}

/// Reads `#[path = "..."]` from the attribute's tokens, so spacing and
/// comments between them are free and a space inside the string is part of
/// the file's name (#20074).
/// The first `path` attribute on a module item, which is the one rustc reads:
/// its literal, and whether it is there in a form that is not read.
fn module_path(module: &ast::Module) -> (Option<String>, bool) {
    use ast::HasAttrs;
    for attr in module.attrs() {
        match path_attribute(attr.syntax()) {
            PathAttribute::Absent => continue,
            PathAttribute::Literal(literal) => return (Some(literal), false),
            PathAttribute::Unread => return (None, true),
        }
    }
    (None, false)
}

fn path_attribute(attr: &SyntaxNode) -> PathAttribute {
    let tokens: Vec<String> = attr
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect();
    // Only `#[path = <string>]` moves the file. Any other attribute, one
    // that mentions `path` included (`cfg_attr(windows, path = "..")`,
    // `cfg(not(path))`), leaves the declaration where the layout puts it.
    let [pound, open, name, equals, string, close] = tokens.as_slice() else {
        return PathAttribute::Absent;
    };
    if (
        pound.as_str(),
        open.as_str(),
        name.as_str(),
        equals.as_str(),
        close.as_str(),
    ) != ("#", "[", "path", "=", "]")
    {
        return PathAttribute::Absent;
    }
    let raw = string.strip_prefix('r').map(|rest| rest.trim_matches('#'));
    let quoted = raw.unwrap_or(string.as_str());
    let literal = quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'));
    match literal {
        Some(literal) if raw.is_some() || !literal.contains('\\') => {
            PathAttribute::Literal(literal.to_string())
        }
        _ => PathAttribute::Unread,
    }
}

/// A name as it binds: `r#Beta` and `Beta` are the same identifier.
fn plain(name: &str) -> String {
    name.replace("r#", "")
}

impl ParentModule {
    /// The scopes that declare the out-of-line `mod <name>;` a provenance
    /// edge records, immediate parent first and the file root last. The
    /// declaring scope is an inline module's item list when the declaration
    /// sits inside `pub mod outer { ... }`, so a mounted test file under that
    /// inline module reads `outer`'s own items rather than the file root's.
    /// `None` when the declaration cannot be located as a module scope.
    pub(super) fn declaring_scopes(
        declarations: &[MountedDeclaration],
        declaration: &str,
        line: usize,
    ) -> Option<Vec<Self>> {
        let name = declaration
            .trim()
            .strip_prefix("mod ")
            .and_then(|rest| rest.strip_suffix(';'))
            .map(|rest| plain(rest.trim()))?;
        let found = Self::declaration_at(declarations, &name, line)?;
        (!found.scopes.is_empty()).then(|| found.scopes.clone())
    }

    /// The `mod <name>;` item a provenance edge records: the one on its
    /// line, or the only one of the name.
    pub(super) fn declaration_at<'a>(
        declarations: &'a [MountedDeclaration],
        name: &str,
        line: usize,
    ) -> Option<&'a MountedDeclaration> {
        let mut candidates = declarations.iter().filter(|item| item.name == name);
        let first = candidates.next()?;
        let rest: Vec<&MountedDeclaration> = candidates.collect();
        std::iter::once(first)
            .chain(rest.iter().copied())
            .find(|item| line != 0 && item.line == line)
            .or_else(|| rest.is_empty().then_some(first))
    }

    /// The root module of `source` and every out-of-line `mod name;` in it,
    /// with the scopes above each and the inline modules enclosing it. Read
    /// once per declaring file: provenance edges are located in it by name
    /// and line, and, since inline declarations are not in the provenance
    /// facts, a file mounted under an inline module is found by searching
    /// these and checking the file layout. `None` when the file does not
    /// parse cleanly.
    pub(super) fn file_declarations(source: &str) -> Option<(Self, Vec<MountedDeclaration>)> {
        let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
        let starts = line_starts(source);
        let line_of = |offset: usize| starts.partition_point(|start| *start <= offset);
        let tree = parse.tree();
        let root = Self::of_scope(tree.syntax());
        // One read per scope, however many `mod name;` items it holds.
        let mut read = std::collections::BTreeMap::new();
        read.insert(
            usize::from(tree.syntax().text_range().start()),
            root.clone(),
        );
        let mut scope_module = |scope: &SyntaxNode| {
            read.entry(usize::from(scope.text_range().start()))
                .or_insert_with(|| Self::of_scope(scope))
                .clone()
        };
        let mut declarations = Vec::new();
        for module in tree.syntax().descendants().filter_map(ast::Module::cast) {
            let Some(name) = module.name().map(|item| plain(item.text())) else {
                continue;
            };
            if module.item_list().is_some() {
                continue;
            }
            let node = module.syntax().clone();
            let mut scopes = Vec::new();
            let mut inline_names = Vec::new();
            let mut inline_paths = Vec::new();
            let mut inline_unread = false;
            let mut current = node.parent();
            let mut valid = true;
            while let Some(scope) = current {
                if ast::SourceFile::can_cast(scope.kind()) {
                    scopes.push(scope_module(&scope));
                    break;
                }
                if ast::ItemList::can_cast(scope.kind()) {
                    scopes.push(scope_module(&scope));
                    match scope.parent().and_then(|parent| {
                        ast::Module::cast(parent)
                            .and_then(|m| m.name().map(|n| (plain(n.text()), module_path(&m))))
                    }) {
                        Some((enclosing, (path, unread))) => {
                            inline_names.push(enclosing);
                            inline_paths.push(path);
                            inline_unread |= unread;
                            current = scope.parent().and_then(|m| m.parent());
                        }
                        None => {
                            valid = false;
                            break;
                        }
                    }
                } else {
                    valid = false;
                    break;
                }
            }
            if !valid {
                scopes.clear();
            }
            inline_names.reverse();
            // Only an attribute is read: a doc comment that mentions
            // `#[path = ".."]` moves nothing (#20074).
            inline_paths.reverse();
            let (path_literal, own_unread) = module_path(&module);
            let path_unread = own_unread || inline_unread;
            declarations.push(MountedDeclaration {
                name,
                line: line_of(usize::from(node.text_range().start())),
                scopes,
                inline_names,
                inline_paths,
                path_literal,
                path_unread,
            });
        }
        Some((root, declarations))
    }

    /// Whether the module has a root-level `use super::*`, and at what depth.
    pub(super) fn super_glob_depth(&self) -> Option<usize> {
        super_depth(&self.uses)
    }

    fn of_scope(scope: &SyntaxNode) -> Self {
        let mut module = Self::default();
        for child in scope.children() {
            if let Some(item) = ast::Use::cast(child.clone()) {
                module.uses.extend(
                    flattened_use_paths(&item.syntax().text().to_string())
                        .into_iter()
                        .map(|import| UsePath {
                            path: plain(&import.path),
                            alias: import.alias.as_deref().map(plain),
                        }),
                );
            } else if let Some(item) = ast::Const::cast(child.clone()) {
                module
                    .consts
                    .extend(item.name().map(|name| plain(name.text())));
            } else if let Some(item) = ast::Static::cast(child.clone()) {
                module
                    .consts
                    .extend(item.name().map(|name| plain(name.text())));
            } else if let Some(item) = ast::Module::cast(child) {
                module
                    .modules
                    .extend(item.name().map(|name| plain(name.text())));
            }
        }
        module
    }
}

fn super_depth(paths: &[UsePath]) -> Option<usize> {
    paths
        .iter()
        .filter(|import| import.alias.is_none())
        .filter_map(|import| {
            let segments = import.path.split("::").collect::<Vec<_>>();
            let (last, heads) = segments.split_last()?;
            (*last == "*" && !heads.is_empty() && heads.iter().all(|seg| *seg == "super"))
                .then_some(heads.len())
        })
        .next()
}

/// What `in_workspace` keeps for one test file.
#[derive(Clone, Debug, Default)]
pub(super) struct TestFileScopes {
    /// `None` when the file did not parse cleanly: imports are then unscoped.
    uses: Option<Vec<ScopedUse>>,
    inline_parents: Vec<InlineParent>,
    /// The `use` items of each module a file-root `use super::*` provably
    /// names (one entry per such glob).
    mounted_parents: Vec<Vec<ParentModule>>,
}

/// How the parent module relates to the input name.
pub(super) struct ParentQuery<'a> {
    pub(super) name: &'a str,
    pub(super) scrutinee_type: Option<&'a str>,
    /// Whether a module glob bringing a same-named constant is considered
    /// (the scrutinee's variants are known).
    pub(super) module_glob_counts: bool,
}

impl TestFileScopes {
    /// Reads `source`. `parent_uses` yields the root-level `use` items of the
    /// module that `depth` file-root `super` segments name, or `None` when the
    /// workspace does not prove it.
    pub(super) fn read(
        source: &str,
        is_owner_file: bool,
        mut parent_modules: impl FnMut(usize) -> Option<Vec<ParentModule>>,
    ) -> Self {
        let mut facts = Self::default();
        if !source.contains("use") {
            facts.uses = Some(Vec::new());
            return facts;
        }
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
            return facts;
        };
        let starts = line_starts(source);
        let line_of = |offset: usize| starts.partition_point(|start| *start <= offset);
        let range_of = |node: &SyntaxNode| {
            let range = node.text_range();
            let end = usize::from(range.end()).saturating_sub(1);
            (line_of(usize::from(range.start())), line_of(end))
        };
        let tree = parse.tree();
        let mut items: Vec<(SyntaxNode, Vec<UsePath>)> = Vec::new();
        for node in tree.syntax().descendants() {
            if let Some(item) = ast::Use::cast(node)
                && let Some(holder) = item.syntax().parent()
            {
                items.push((
                    holder,
                    flattened_use_paths(&item.syntax().text().to_string()),
                ));
            }
        }
        let is_root = |holder: &SyntaxNode| ast::SourceFile::can_cast(holder.kind());
        for (holder, paths) in &items {
            if is_root(holder)
                && !is_owner_file
                && let Some(depth) = super_depth(paths)
                && let Some(parent) = parent_modules(depth)
            {
                facts.mounted_parents.push(parent);
            }
            if is_owner_file
                && super_depth(paths) == Some(1)
                && let Some(module) = holder
                    .parent()
                    .filter(|node| ast::Module::can_cast(node.kind()))
                && let Some(enclosing) = module.parent()
            {
                facts.inline_parents.push(InlineParent {
                    range: range_of(&module),
                    parent: ParentModule::of_scope(&enclosing),
                });
            }
        }
        facts.uses = Some(
            items
                .iter()
                .map(|(holder, paths)| ScopedUse {
                    paths: paths.clone(),
                    scope: (!is_root(holder)).then(|| range_of(holder)),
                })
                .collect(),
        );
        facts
    }

    /// The imports whose scope holds the test (lines `start..=end`): file-root
    /// imports and those in a module or block around it. `None` when the file
    /// was not read, so the caller keeps the unscoped imports.
    pub(super) fn imports_in_scope(
        &self,
        start: usize,
        end: usize,
    ) -> Option<impl Iterator<Item = &UsePath>> {
        let uses = self.uses.as_ref()?;
        Some(
            uses.iter()
                .filter(move |item| {
                    item.scope
                        .is_none_or(|(from, to)| from <= start && end <= to)
                })
                .flat_map(|item| item.paths.iter()),
        )
    }

    /// Whether a module the test's `use super::*` provably names binds the
    /// input's name outside the scrutinee's enum.
    pub(super) fn parent_binds_outside_enum(
        &self,
        start: usize,
        end: usize,
        query: &ParentQuery<'_>,
    ) -> bool {
        // The innermost inline module holding the glob is the one `super`
        // names for a test inside it.
        let inline = self
            .inline_parents
            .iter()
            .filter(|parent| parent.range.0 <= start && end <= parent.range.1)
            .min_by_key(|parent| parent.range.1 - parent.range.0);
        inline
            .map(|parent| std::slice::from_ref(&parent.parent))
            .into_iter()
            .chain(self.mounted_parents.iter().map(Vec::as_slice))
            .flatten()
            .any(|module| {
                module.consts.iter().any(|name| name == query.name)
                    || binds_outside_enum(module, query)
            })
    }
}

/// Whether `uses` (one module's `use` items) bind `query.name` to something
/// other than the scrutinee's variant: an explicit import or alias of the
/// name that does not come from the enum, or a module glob when no import of
/// the module brings the name in as the enum's variant.
fn binds_outside_enum(module: &ParentModule, query: &ParentQuery<'_>) -> bool {
    let uses = module.uses.as_slice();
    // `mod std;`, `use other as alloc;` or `use other::core;` in the module
    // makes a bare `std::*` name the workspace's own module.
    let rebound = |root: &str| {
        module.modules.iter().any(|name| name == root)
            || uses.iter().any(|import| match &import.alias {
                Some(alias) => alias == root,
                None => {
                    // `use h::alloc::{self};` binds `alloc`; `use ::core;` and
                    // `use std;` name the library itself.
                    let path = import.path.trim_start_matches("::");
                    let path = path.strip_suffix("::self").unwrap_or(path);
                    path.contains("::") && path.rsplit("::").next() == Some(root)
                }
            })
    };
    let from_enum = |import: &UsePath| {
        let mut segments = import.path.rsplit("::");
        let last = segments.next().unwrap_or("");
        let before = segments.next();
        let last = if last == "self" {
            before.unwrap_or("")
        } else {
            last
        };
        let before = if import.path.ends_with("::self") {
            segments.next()
        } else {
            before
        };
        query.scrutinee_type.is_some() && before == query.scrutinee_type && last == query.name
    };
    let enum_glob = |import: &UsePath| {
        let mut segments = import.path.rsplit("::");
        import.alias.is_none()
            && segments.next() == Some("*")
            && query.scrutinee_type.is_some()
            && segments.next() == query.scrutinee_type
    };
    let mut enum_brings_name = false;
    for import in uses {
        if enum_glob(import) || (import.alias.is_none() && from_enum(import)) {
            enum_brings_name = true;
            continue;
        }
        let mut segments = import.path.rsplit("::");
        let last = segments.next().unwrap_or("");
        let last = if last == "self" {
            segments.next().unwrap_or("")
        } else {
            last
        };
        let binds = match &import.alias {
            Some(alias) => alias == query.name && !from_enum(import),
            None => last == query.name,
        };
        if binds {
            return true;
        }
    }
    query.module_glob_counts
        && !enum_brings_name
        && uses.iter().any(|import| {
            // A glob of another type's variants (`Other::*`) is read by the
            // caller's own-scope rules, and the standard library declares no
            // CamelCase constant: `use std::collections::*;` beside the
            // tests cannot rebind a variant's name (#19659 review).
            let mut segments = import.path.rsplit("::");
            let extern_root = import.path.starts_with("::");
            let root = import.path.trim_start_matches("::");
            let root = root.split("::").next().unwrap_or("");
            import.alias.is_none()
                && segments.next() == Some("*")
                && !segments.next().is_some_and(|module| {
                    matches!(module, "super" | "self")
                        || module.starts_with(|ch: char| ch.is_ascii_uppercase())
                })
                && !(matches!(root, "std" | "core" | "alloc") && (extern_root || !rebound(root)))
        })
}

fn line_starts(source: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect()
}
