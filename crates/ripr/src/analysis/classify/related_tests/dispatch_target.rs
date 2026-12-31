//! Calls of an owner's name that method resolution sends elsewhere (#15273).
//!
//! A trait default method runs only for types whose impl does not override
//! it: `Unit.advance()` runs `impl Counter for Unit { fn advance }` when that
//! impl defines one. A trait impl method is not what `Square(3).area()` runs
//! when `Square` also has an inherent `area(&self)`, because inherent methods
//! take method-call syntax first. An inherent `area(self)` takes it too when
//! the receiver is an owned `Square`: the by-value step comes before the `&`
//! step that finds the trait impl (#15428).
//!
//! These readings only refuse, and only on positive evidence. Every call of
//! the name in the test has to resolve, by the same receiver typing the
//! owner-call relation already uses, to a type that sends it elsewhere. A
//! call ripr cannot type, a call on a type that runs the owner, and (for the
//! inherent case) any mention of the trait in the test keep the relation the
//! caller already had. An unreadable call never turns into a new gap.
//!
//! One receiver is read the other way (#15752): a call on a `dyn Trait`
//! receiver of the default's own trait runs the boxed value's vtable entry,
//! so when some impl overrides the method, the default keeps its credit
//! only if every binding boxes a readable type that none of the overrides
//! is for. A binding from a factory declared to return `dyn Trait` or
//! `impl Trait` (a path or method call) hides its type the same way; a
//! plain `Box::new(value)` binding has the value's type, and a
//! trait-qualified `Trait::method(&*s)` reads `s` like a method receiver. The calls of a same-file
//! assertion helper whose facts the test carries are read in the helper's
//! own body, its parameters typed by their annotations.

use super::super::call_identity;
use super::{
    FunctionContainer, FunctionSummary, RustIndex, TestSummary, call_site_resolves_to_type,
    compact_impl_type_name, first_argument_span, ident_boundary, ident_ending_at,
    impl_self_type_name, impl_trait_name_from_path, live_let_statement_before,
    mask_comments_and_strings, matching_open, method_call_sites, owner_trait_name, package_prefix,
};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasName, HasVisibility},
};

/// Whether every call of a trait default method's name in `test` resolves
/// to a type whose impl of that trait overrides the default, so none of them
/// runs `owner`. `same_name_ids` are the indexed symbol ids sharing the
/// owner's name. `false` whenever any part of that is not established.
pub(super) fn every_call_runs_an_override(
    test: &TestSummary,
    owner: &FunctionSummary,
    same_name_ids: &[&str],
    index: &RustIndex,
) -> bool {
    let FunctionContainer::Trait { trait_name } = &owner.item.container else {
        return false;
    };
    let trait_name = impl_trait_name_from_path(trait_name);
    let override_ids: Vec<&str> = same_name_ids
        .iter()
        .copied()
        .filter(|id| *id != owner.id.0.as_str())
        .filter(|id| owner_trait_name(id).as_deref() == Some(trait_name))
        .collect();
    if override_ids.is_empty() {
        return false;
    }
    let overriding: Vec<String> = override_ids
        .iter()
        // A generic trait (`impl Counter<u8> for Fast`) or self type
        // (`impl Counter for Fast<u8>`) does not say which instantiations
        // override: `Counter<u16>` or `Fast<u16>` may keep the default. A
        // reference self type (`impl Counter for &Fast`) is not `Fast`.
        .filter(|id| {
            id.rsplit_once(" for ").is_some_and(|(head, ty)| {
                !head.contains('<') && !ty.contains('<') && !ty.trim_start().starts_with('&')
            })
        })
        .filter_map(|id| impl_self_type_name(id))
        .collect();
    // Every same-named candidate must be compiled in and each overriding
    // type must be the only type of that name, so a cfg-gated override or a
    // namesake in another module cannot stand for the type the test calls.
    // Without that, a call typed as an overriding value is not read; a
    // trait-object call below still is, since it only ever refuses.
    let typed_overrides = !overriding.is_empty()
        && !same_name_ids
            .iter()
            .filter(|id| **id != owner.id.0.as_str())
            .any(|id| candidate_cfg_gated(id, test, index))
        && overriding.iter().all(|ty| declared_once(ty, index));
    let name = owner.name.as_str();
    // #15752: a same-file assertion helper's calls are the test's calls
    // too (`fn check(s: &dyn Shape) { assert_eq!(s.area(), 7) }`), so each
    // helper body is read the way the test body is. A helper call this
    // cannot place in an indexed function keeps the relation.
    let Some(helpers) = helper_bodies(test, name, index) else {
        return false;
    };
    let mut any_site = false;
    let every_site_overrides = std::iter::once(test).chain(&helpers).all(|body| {
        let masked = mask_comments_and_strings(&body.body);
        if !every_mention_is_a_call(&masked, name) {
            return false;
        }
        // #17310: a name aliased to an overriding type (`use shapes::Square
        // as Circle;`) types its calls as that override, read in the scope
        // of this body: a test-local alias does not reach a helper.
        let mut typed = overriding.clone();
        if typed_overrides {
            typed.extend(alias_names(&overriding, body, index));
        }
        let overrides = Overrides {
            trait_name,
            overriding: &overriding,
            typed: &typed,
            typed_ok: typed_overrides,
            ids: &override_ids,
        };
        method_call_sites(&masked, name).all(|at| {
            any_site = true;
            overrides.run_at(body, &masked, at, name, index)
        })
    });
    any_site && every_site_overrides
}

/// #17310: the names that denote one of `types` through an alias: a rename
/// (`use shapes::Square as Circle;`, also inside a use group) or a type
/// alias (`type Circle = shapes::Square;`) that `test` spells as a type.
/// One in `test`'s scope (its fn body, or a module it sees) counts whatever
/// else shares its name, since it shadows a glob or prelude namesake there.
/// One declared elsewhere counts only when no struct, enum or union has
/// that name, so the alias is all it can mean.
fn alias_names(types: &[String], test: &TestSummary, index: &RustIndex) -> Vec<String> {
    let mentions: Vec<&str> = types.iter().map(String::as_str).collect();
    let mut aliases: Vec<String> = Vec::new();
    let scan = alias_declarations(test, index, &mentions);
    for declaration in &scan.declarations {
        if declaration
            .target
            .as_ref()
            .is_some_and(|target| types.contains(target))
            && !declaration.glob
            && !aliases.contains(&declaration.alias)
            && !types.contains(&declaration.alias)
            && scan.counts(declaration, index)
        {
            aliases.push(declaration.alias.clone());
        }
    }
    aliases
}

/// #17310: whether `name`, as `test` spells it, may denote another type
/// through an alias that counts there (see `alias_names`), so the type it
/// spells narrows nothing.
fn name_may_be_alias(name: &str, test: &TestSummary, index: &RustIndex) -> bool {
    let scan = alias_declarations(test, index, &[name]);
    scan.declarations
        .iter()
        .any(|declaration| declaration.alias == name && scan.counts(declaration, index))
}

/// #17315: [`name_may_be_alias`] for `name` spelled after the module path
/// `qualifier` (`shapes::al` of `shapes::al::Circle`): an alias of that name
/// that the path names, or any alias when no type takes the name. An empty
/// qualifier reads the bare name.
pub(in crate::analysis::classify) fn path_may_be_alias(
    qualifier: &[String],
    name: &str,
    test: &TestSummary,
    index: &RustIndex,
) -> bool {
    if qualifier.is_empty() {
        return name_may_be_alias(name, test, index);
    }
    let scan = alias_declarations(test, index, &[name]);
    // A path rooted in another crate's own modules (`crate::Circle`,
    // `m::Circle` for a `mod m` of an integration test) is not resolved
    // here, so it reads as the bare name does, or as any alias of that
    // name declared in that crate.
    let first = qualifier[0].as_str();
    let unbound = !scan.bindings.iter().any(|(bound, _)| bound == first);
    if scan.test_module.is_none()
        && unbound
        && (matches!(first, "crate" | "self" | "super")
            || scan.local_modules.iter().any(|module| module == first))
    {
        // An alias in that crate's own files may be what it names.
        return name_may_be_alias(name, test, index)
            || scan.declarations.iter().any(|declaration| {
                !declaration.glob && declaration.alias == name && declaration.module.is_none()
            });
    }
    scan.declarations.iter().any(|declaration| {
        !declaration.glob
            && declaration.alias == name
            && (declared_count(name, index) == 0
                || scan
                    .spelled_names_module(qualifier, declaration)
                    .unwrap_or(true))
    })
}

/// One alias declaration a test may see.
#[derive(Clone)]
struct AliasDeclaration {
    alias: String,
    /// The last segment of the path it renames or aliases, when a path.
    target: Option<String>,
    /// The test's scope holds the declaration.
    in_scope: bool,
    /// A glob import of `target`'s items (`use shapes::E::*;`), not an
    /// alias; `alias` is then `*`.
    glob: bool,
    /// The path of the module declaring it, from the crate root: its file's
    /// module (`geom` for `src/geom.rs`) then any enclosing `mod`s; empty at
    /// the library's root. `None` in a file of another crate (`tests/`),
    /// which no path from the test reaches.
    module: Option<Vec<String>>,
    /// The range of the block or module declaring it, when that is in the
    /// test's file.
    scope: Option<ra_ap_syntax::TextRange>,
}

/// A plain `use` in the test's scope that names one item: `use
/// shapes::al::Circle;` (or `use shapes::al::{Circle};`) has qualifier
/// `shapes::al` and name `Circle`.
#[derive(Clone)]
struct ScopedImport {
    qualifier: Vec<String>,
    name: String,
    /// The module the `use` is written in (`None` in another crate's file).
    module: Option<Vec<String>>,
    /// The module the `use` is written in, read within its own crate: the
    /// path of `module`, or the enclosing `mod`s from another crate's root.
    location: Vec<String>,
    /// The range of the block or module holding the `use`.
    scope: ra_ap_syntax::TextRange,
}

/// A glob `use` in the test's scope (`use shapes::al::*;`, `use super::*;`):
/// the path it imports the items of, and the module it is written in.
struct GlobImport {
    path: Vec<String>,
    module: Option<Vec<String>>,
}

/// The alias declarations a test may see, and the plain imports in its
/// scope that may reach one declared elsewhere.
struct AliasScan {
    declarations: Vec<AliasDeclaration>,
    imports: Vec<ScopedImport>,
    /// The imports `imports` reach through a re-export in a `mod` of the
    /// test's own file (`mod m { pub use shapes::al::Circle; }` makes `use
    /// m::Circle;` import `shapes::al::Circle`). Read only by [`Self::counts`].
    reexported: Vec<ScopedImport>,
    /// The glob imports in the test's scope.
    globs: Vec<GlobImport>,
    /// The names of the `mod` items in the test's file.
    local_modules: Vec<String>,
    /// The masked text of the test body, for paths it spells in full
    /// (`shapes::al::Circle::new(3)`, `al::Circle` after `use shapes::al;`).
    masked_test: String,
    /// The module the test is written in (`None` in another crate's file,
    /// such as an integration test).
    test_module: Option<Vec<String>>,
    /// The names that imports in the test's scope bind, with the library
    /// path each names (`al` -> `x::al` after `use shapes::x::al;`).
    bindings: Vec<(String, Vec<String>)>,
}

impl AliasScan {
    /// Whether `declaration` may decide what its name means in the test:
    /// it is in the test's scope, a `use` in that scope or a path in the
    /// test body names it through its module (`use shapes::al::Circle;`,
    /// `shapes::al::Circle::new(3)` for `mod al`), or no struct, enum or
    /// union takes its name.
    fn counts(&self, declaration: &AliasDeclaration, index: &RustIndex) -> bool {
        declaration.in_scope
            || declared_count(&declaration.alias, index) == 0
            || self.imports.iter().chain(&self.reexported).any(|import| {
                import.name == declaration.alias
                    && self.names_module(&import.qualifier, import.module.as_deref(), declaration)
            })
            || spelled_qualifiers(&self.masked_test, &declaration.alias, true)
                .iter()
                .any(|qualifier| {
                    self.names_module(qualifier, self.test_module.as_deref(), declaration)
                })
            // A glob of the declaring module brings the alias's name
            // (`use shapes::al::*;`). An explicit item of that name would
            // take precedence; reading the glob anyway only refuses.
            || self.globs.iter().any(|glob| {
                names_declaring_module(&glob.path, glob.module.as_deref(), &[], declaration)
            })
    }

    /// Whether `qualifier`, as the test spells it, may name the module
    /// declaring `declaration`. A leading `::` (an empty first segment)
    /// roots the path at an extern crate, which another crate (an
    /// integration test) reaches the library by. `None` when the spelling is
    /// not read: an empty segment elsewhere, or a leading `::` in the
    /// library itself, whose own crate it does not name.
    fn spelled_names_module(
        &self,
        qualifier: &[String],
        declaration: &AliasDeclaration,
    ) -> Option<bool> {
        let (extern_root, path) = match qualifier.split_first() {
            Some((first, rest)) if first.is_empty() => (true, rest),
            _ => (false, qualifier),
        };
        if path.is_empty()
            || path.iter().any(String::is_empty)
            || (extern_root && self.test_module.is_some())
        {
            return None;
        }
        Some(if extern_root {
            names_declaring_module(path, None, &[], declaration)
        } else {
            self.names_module(path, self.test_module.as_deref(), declaration)
        })
    }

    /// Whether `qualifier`, written in `module`, may name the module
    /// declaring `declaration`: resolved directly, or, for a first segment
    /// no import binds, through a glob in the test's scope that may bring
    /// it (`al::Circle` after `use super::*;` in a unit test module).
    fn names_module(
        &self,
        qualifier: &[String],
        module: Option<&[String]>,
        declaration: &AliasDeclaration,
    ) -> bool {
        names_declaring_module(qualifier, module, &self.bindings, declaration)
            || qualifier.first().is_some_and(|first| {
                !matches!(first.as_str(), "crate" | "self" | "super")
                    && !self.bindings.iter().any(|(name, _)| name == first)
            }) && self.globs.iter().any(|glob| {
                let mut path = glob.path.clone();
                path.extend(qualifier.iter().cloned());
                names_declaring_module(&path, glob.module.as_deref(), &[], declaration)
            })
    }

    /// Whether an explicit import in the test's scope names `variant` from
    /// somewhere other than `ty`, in the scope of `glob` or inside it, so it
    /// takes precedence over the glob (`use shapes::A;` beside `use
    /// shapes::E::*;`).
    fn shadows_glob(&self, glob: &AliasDeclaration, ty: &str, variant: &str) -> bool {
        glob.scope.is_some_and(|scope| {
            self.imports.iter().any(|import| {
                import.name == variant
                    && import.qualifier.last().map(String::as_str) != Some(ty)
                    && scope.contains_range(import.scope)
            })
        })
    }
}

/// The library module a path's qualifier names, written in `module` (a
/// library module path, or `None` in another crate's file such as an
/// integration test) where `bindings` are the imported names in scope:
/// `crate`, `self` and `super` resolve against `module`; a bound first
/// segment against its import; any other first segment is a child module
/// in the library, and the library crate's name in another crate.
fn resolve_module_path(
    qualifier: &[String],
    module: Option<&[String]>,
    bindings: &[(String, Vec<String>)],
) -> Option<Vec<String>> {
    let (first, rest) = qualifier.split_first()?;
    let mut path = match first.as_str() {
        "crate" => {
            module?;
            Vec::new()
        }
        "self" => module?.to_vec(),
        "super" => {
            let mut path = module?.to_vec();
            path.pop()?;
            path
        }
        _ => match bindings.iter().find(|(name, _)| name == first) {
            Some((_, bound)) => bound.clone(),
            None => match module {
                Some(module) => {
                    let mut path = module.to_vec();
                    path.push(first.clone());
                    path
                }
                None => Vec::new(),
            },
        },
    };
    for segment in rest {
        match segment.as_str() {
            "super" => {
                path.pop()?;
            }
            "self" => {}
            _ => path.push(segment.clone()),
        }
    }
    Some(path)
}

/// Whether `qualifier`, written in `module`, names the module declaring
/// `declaration`.
fn names_declaring_module(
    qualifier: &[String],
    module: Option<&[String]>,
    bindings: &[(String, Vec<String>)],
    declaration: &AliasDeclaration,
) -> bool {
    declaration.module.is_some()
        && resolve_module_path(qualifier, module, bindings) == declaration.module
}

/// The qualifiers `masked` spells before `name` in a path: `shapes::al` for
/// `shapes::al::Circle::new(3)`. A tuple-constructor call (`al::Circle(3)`)
/// counts only `with_constructors`.
fn spelled_qualifiers(masked: &str, name: &str, with_constructors: bool) -> Vec<Vec<String>> {
    let mut qualifiers = Vec::new();
    for (at, _) in masked.match_indices(name) {
        if !ident_boundary(masked, at, at + name.len())
            || (!with_constructors && masked[at + name.len()..].trim_start().starts_with('('))
        {
            continue;
        }
        let mut segments = Vec::new();
        let mut rest = masked[..at].trim_end();
        while let Some(before) = rest.strip_suffix("::") {
            let before = before.trim_end();
            let Some(segment) = ident_ending_at(before, before.len()) else {
                break;
            };
            segments.push(segment.to_owned());
            rest = before[..before.len() - segment.len()].trim_end();
        }
        if !segments.is_empty() {
            segments.reverse();
            qualifiers.push(segments);
        }
    }
    qualifiers
}

/// The module path a library source file is, from its crate root: `geom`
/// for `src/geom.rs` or `src/geom/mod.rs`, `a::b` for `src/a/b.rs`, empty
/// for `src/lib.rs`. `None` for a file of another crate: a binary
/// (`main.rs`, `src/bin/*`), a test, bench or example outside `src`.
fn file_module_path(path: &std::path::Path) -> Option<Vec<String>> {
    let components: Vec<&str> = path
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect();
    let src = components
        .iter()
        .rposition(|component| *component == "src")?;
    let mut segments: Vec<String> = components[src + 1..]
        .iter()
        .map(|component| (*component).to_owned())
        .collect();
    let file = segments.pop()?;
    if segments.first().is_some_and(|segment| segment == "bin") {
        return None;
    }
    let stem = file.strip_suffix(".rs").unwrap_or(&file);
    if segments.is_empty() && stem == "main" {
        return None;
    }
    if !matches!(stem, "lib" | "main" | "mod") {
        segments.push(stem.to_owned());
    }
    Some(segments)
}

/// The segments of `path`, outermost first (`crate`, `al`, `Circle`).
fn path_segments(path: Option<ast::Path>) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = path;
    while let Some(path) = current {
        if let Some(segment) = path.segment() {
            segments.push(segment.syntax().text().to_string());
        }
        current = path.qualifier();
    }
    segments.reverse();
    segments
}

/// The whole path a use tree names, with the paths of the trees around it
/// (`shapes::al::Circle` for the `Circle` in `use shapes::al::{Circle};`).
pub(super) fn use_tree_path(tree: &ast::UseTree) -> Vec<String> {
    let mut segments = path_segments(tree.path());
    for outer in tree
        .syntax()
        .ancestors()
        .skip(1)
        .filter_map(ast::UseTree::cast)
    {
        let mut prefix = path_segments(outer.path());
        prefix.extend(segments);
        segments = prefix;
    }
    segments
}

/// The path from the crate root of the module holding `node` in the file
/// at `path`: the file's module, then each enclosing `mod`.
fn module_path_of(path: &std::path::Path, node: &ra_ap_syntax::SyntaxNode) -> Option<Vec<String>> {
    let mut module = file_module_path(path)?;
    let mut inner: Vec<String> = node
        .ancestors()
        .filter_map(ast::Module::cast)
        .filter_map(|item| item.name())
        .map(|name| name.text().to_string())
        .collect();
    inner.reverse();
    module.extend(inner);
    Some(module)
}

/// The module holding `node` in the file at `path`, read within its own
/// crate: [`module_path_of`] in a library file, else the enclosing `mod`s
/// from the root of the file's crate (an integration test's own modules).
fn location_of(path: &std::path::Path, node: &ra_ap_syntax::SyntaxNode) -> Vec<String> {
    module_path_of(path, node).unwrap_or_else(|| {
        let mut inner: Vec<String> = node
            .ancestors()
            .filter_map(ast::Module::cast)
            .filter_map(|item| item.name())
            .map(|name| name.text().to_string())
            .collect();
        inner.reverse();
        inner
    })
}

/// The module a `use` path's qualifier names within the crate it is
/// written in, from `location`: `crate`, `self` and `super` as usual, and
/// any other first segment a child of `location`. `None` when `super`
/// passes the crate root.
fn resolve_within_crate(qualifier: &[String], location: &[String]) -> Option<Vec<String>> {
    let mut path = location.to_vec();
    for (at, segment) in qualifier.iter().enumerate() {
        match segment.as_str() {
            "crate" if at == 0 => path.clear(),
            "self" => {}
            "super" => {
                path.pop()?;
            }
            _ => path.push(segment.clone()),
        }
    }
    Some(path)
}

/// The imports `imports` reach through re-exports at the level of a `mod`
/// of the test's file (`use m::Circle;` beside `mod m { pub use
/// shapes::al::Circle; }` or `pub use shapes::al::*;` imports
/// `shapes::al::Circle`), each hop read where its own `use` is written.
fn reexported_imports(imports: &[ScopedImport], module_uses: &[ScopedImport]) -> Vec<ScopedImport> {
    let mut reached: Vec<ScopedImport> = Vec::new();
    let mut frontier: Vec<ScopedImport> = imports.iter().map(ScopedImport::clone).collect();
    // Each hop adds an import not reached before, and there are finitely
    // many (one per `use` and name), so this ends.
    while let Some(import) = frontier.pop() {
        let Some(target) = resolve_within_crate(&import.qualifier, &import.location) else {
            continue;
        };
        for module_use in module_uses {
            if module_use.location != target
                || (module_use.name != import.name && module_use.name != "*")
            {
                continue;
            }
            let next = ScopedImport {
                qualifier: module_use.qualifier.clone(),
                name: import.name.clone(),
                module: module_use.module.clone(),
                location: module_use.location.clone(),
                scope: module_use.scope,
            };
            if reached.iter().any(|seen| {
                seen.scope == next.scope
                    && seen.qualifier == next.qualifier
                    && seen.name == next.name
            }) {
                continue;
            }
            reached.push(next.clone());
            frontier.push(next);
        }
    }
    reached
}

/// The block, module or file whose items `node` belongs to.
fn item_scope(node: &ra_ap_syntax::SyntaxNode) -> Option<ra_ap_syntax::SyntaxNode> {
    node.ancestors().skip(1).find(|ancestor| {
        ast::BlockExpr::can_cast(ancestor.kind())
            || ast::Module::can_cast(ancestor.kind())
            || ast::SourceFile::can_cast(ancestor.kind())
    })
}

/// Whether the item `node`, in the file whose tree is `root`, is in the
/// scope of the test starting at byte `at` of that file: the scope declaring
/// it holds the test, either the test fn's own body (or a block holding the
/// test), or a module (the file or a `mod`) whose every child `mod` down to
/// the test glob-imports `super`. An item in another fn's body, or in a
/// parent module the test's `mod` does not import, is not.
fn in_test_scope(
    root: &ra_ap_syntax::SyntaxNode,
    at: Option<ra_ap_syntax::TextSize>,
    node: &ra_ap_syntax::SyntaxNode,
) -> bool {
    let Some(at) = at else {
        return false;
    };
    let Some(scope) = item_scope(node) else {
        return false;
    };
    if ast::BlockExpr::can_cast(scope.kind()) {
        return scope.text_range().contains(at)
            || scope
                .parent()
                .and_then(ast::Fn::cast)
                .is_some_and(|function| function.syntax().text_range().contains(at));
    }
    if !scope.text_range().contains(at) {
        return false;
    }
    let Some(token) = root.token_at_offset(at).right_biased() else {
        return false;
    };
    token
        .parent_ancestors()
        .take_while(|ancestor| *ancestor != scope)
        .filter_map(ast::Module::cast)
        .all(|module| {
            module.item_list().is_some_and(|items| {
                ast::HasModuleItem::items(&items).any(|item| {
                    matches!(item, ast::Item::Use(_))
                        && item
                            .syntax()
                            .text()
                            .to_string()
                            .split_whitespace()
                            .collect::<String>()
                            .contains("super::*")
                })
            })
        })
}

/// The byte where the test's first line of code starts in `source`, the
/// text of the test's file.
fn test_offset(source: &str, test: &TestSummary) -> Option<ra_ap_syntax::TextSize> {
    let line = line_start_offset(source, test.start_line)?;
    let at = line + source[line..].len() - source[line..].trim_start().len();
    u32::try_from(at).ok().map(ra_ap_syntax::TextSize::from)
}

/// The renames and `type` aliases in workspace files that mention one of
/// `mentions`. A `type` alias names a type, not a value: `Circle(3)` beside
/// `type Circle = Square;` still builds the glob-imported `Circle` (or does
/// not compile), so it is listed only when `test` also spells it in a type
/// position (`Circle::new`, `let c: Circle`).
fn alias_declarations(test: &TestSummary, index: &RustIndex, mentions: &[&str]) -> AliasScan {
    let mut declarations = Vec::new();
    let mut imports = Vec::new();
    let mut globs = Vec::new();
    let mut local_modules = Vec::new();
    // Plain imports at the level of a `mod` in the test's file, which a
    // `use` naming that `mod` reaches (`mod m { pub use shapes::al::Circle; }`).
    let mut module_uses: Vec<ScopedImport> = Vec::new();
    let mut renames: Vec<(String, Vec<String>, Option<Vec<String>>)> = Vec::new();
    let mut test_module = None;
    let masked_test = mask_comments_and_strings(&test.body);
    let last_segment = |path: Option<ast::Path>| {
        path.and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string())
    };
    for (path, facts) in index.files().iter() {
        let test_file = *path == test.file;
        // Only a `use .. as`, a `type` item or a glob declares one; the
        // test's own file also holds its imports.
        if !test_file
            && (!mentions
                .iter()
                .any(|mention| facts.source.contains(mention))
                || !(facts.source.contains(" as ")
                    || facts.source.contains("type ")
                    || facts.source.contains("::*")))
        {
            continue;
        }
        let Some(parse) = parse_clean_source_file(&facts.source) else {
            continue;
        };
        let root = parse.tree().syntax().clone();
        let at = test_file
            .then(|| test_offset(&facts.source, test))
            .flatten();
        let module_of = |node: &ra_ap_syntax::SyntaxNode| module_path_of(path, node);
        if let Some(token) = at.and_then(|at| root.token_at_offset(at).right_biased())
            && let Some(node) = token.parent()
        {
            test_module = module_of(&node);
        }
        if test_file {
            local_modules.extend(
                root.descendants()
                    .filter_map(ast::Module::cast)
                    .filter_map(|module| module.name())
                    .map(|name| name.text().to_string()),
            );
        }
        let scope_of = |node: &ra_ap_syntax::SyntaxNode| {
            test_file
                .then(|| item_scope(node))
                .flatten()
                .map(|scope| scope.text_range())
        };
        for tree in root.descendants().filter_map(ast::UseTree::cast) {
            let glob = tree.star_token().is_some();
            let rename = tree.rename().and_then(|rename| rename.name());
            if glob && at.is_some() && in_test_scope(&root, at, tree.syntax()) {
                globs.push(GlobImport {
                    path: use_tree_path(&tree),
                    module: module_of(tree.syntax()),
                });
            } else if glob
                && test_file
                && let Some(scope) = item_scope(tree.syntax())
                && ast::Module::can_cast(scope.kind())
            {
                // A glob at the level of a `mod` of the test's file, which
                // a `use` naming that `mod` may reach (`mod m { pub use
                // shapes::al::*; }`).
                module_uses.push(ScopedImport {
                    qualifier: use_tree_path(&tree),
                    name: "*".to_owned(),
                    module: module_of(tree.syntax()),
                    location: location_of(path, tree.syntax()),
                    scope: scope.text_range(),
                });
            }
            if !glob && rename.is_none() {
                // A plain import in the test's scope (`use shapes::al::Circle;`),
                // or at the level of a `mod` in the test's file.
                let in_scope = at.is_some() && in_test_scope(&root, at, tree.syntax());
                if test_file
                    && tree.use_tree_list().is_none()
                    && let Some(scope) = item_scope(tree.syntax())
                    && (in_scope || ast::Module::can_cast(scope.kind()))
                {
                    let mut qualifier = use_tree_path(&tree);
                    // `use shapes::al::{self};` imports `al`.
                    if qualifier.last().is_some_and(|segment| segment == "self") {
                        qualifier.pop();
                    }
                    if let Some(name) = qualifier.pop() {
                        let import = ScopedImport {
                            qualifier,
                            name,
                            module: module_of(tree.syntax()),
                            location: location_of(path, tree.syntax()),
                            scope: scope.text_range(),
                        };
                        if in_scope {
                            imports.push(import);
                        } else {
                            module_uses.push(import);
                        }
                    }
                }
                continue;
            }
            // A rename in the test's scope binds its name too (`use shapes
            // as s;`, `use shapes::al as m;`).
            if !glob
                && at.is_some()
                && tree.use_tree_list().is_none()
                && in_test_scope(&root, at, tree.syntax())
                && let Some(name) = &rename
            {
                renames.push((
                    name.text().to_string(),
                    use_tree_path(&tree),
                    module_of(tree.syntax()),
                ));
            }
            let alias = match rename {
                Some(name) => name.text().to_string(),
                None => "*".to_owned(),
            };
            declarations.push(AliasDeclaration {
                alias,
                target: last_segment(tree.path()),
                in_scope: in_test_scope(&root, at, tree.syntax()),
                glob,
                module: module_of(tree.syntax()),
                scope: scope_of(tree.syntax()),
            });
        }
        // A `type` alias names a type, not a value: `Circle(3)` beside
        // `type Circle = Square;` still builds the glob-imported `Circle`.
        // In the test's scope it counts only where the test spells it bare
        // in a type position; a qualified spelling (`shapes::al::Circle::new`)
        // counts only through its own path.
        for item in root.descendants().filter_map(ast::TypeAlias::cast) {
            let Some(alias) = item.name().map(|name| name.text().to_string()) else {
                continue;
            };
            let bare_type_use =
                crate::analysis::classify::owner_pin::dyn_box::used_outside_constructor(
                    &masked_test,
                    &alias,
                );
            if !bare_type_use && spelled_qualifiers(&masked_test, &alias, false).is_empty() {
                continue;
            }
            let target = match item.ty() {
                Some(ast::Type::PathType(target)) => last_segment(target.path()),
                _ => None,
            };
            declarations.push(AliasDeclaration {
                alias,
                target,
                in_scope: bare_type_use && in_test_scope(&root, at, item.syntax()),
                glob: false,
                module: module_of(item.syntax()),
                scope: scope_of(item.syntax()),
            });
        }
    }
    follow_reexports(&mut declarations, test, index);
    let reexported = reexported_imports(&imports, &module_uses);
    // Each imported name binds the library path it names; a `use` path
    // resolves its own first segment without the other bindings.
    let bindings = imports
        .iter()
        .map(|import| {
            let mut path = import.qualifier.clone();
            path.push(import.name.clone());
            (import.name.clone(), path, import.module.clone())
        })
        .chain(renames)
        .filter_map(|(name, path, module)| {
            resolve_module_path(&path, module.as_deref(), &[]).map(|resolved| (name, resolved))
        })
        .collect();
    AliasScan {
        declarations,
        imports,
        reexported,
        globs,
        local_modules,
        masked_test,
        test_module,
        bindings,
    }
}

/// Adds, for each alias in `declarations`, the modules that re-export it
/// with a plain or glob `use` (`pub mod pre { pub use crate::al::Circle; }`
/// or `pub use crate::al::*;` makes `pre::Circle` the alias too), through
/// any number of re-exports.
fn follow_reexports(
    declarations: &mut Vec<AliasDeclaration>,
    test: &TestSummary,
    index: &RustIndex,
) {
    let names: Vec<String> = declarations
        .iter()
        .filter(|declaration| !declaration.glob)
        .map(|declaration| declaration.alias.clone())
        .collect();
    if names.is_empty() {
        return;
    }
    // (module re-exporting, qualifier, name) for each plain `use` outside
    // the test's file that names one of the aliases, and (module, path,
    // `*`) for each glob `use` there.
    let mut reexports: Vec<(Option<Vec<String>>, Vec<String>, String)> = Vec::new();
    for (path, facts) in index.files().iter() {
        if *path == test.file
            || (!names
                .iter()
                .any(|name| facts.source.contains(name.as_str()))
                && !facts.source.contains("::*"))
            || !facts.source.contains("use ")
        {
            continue;
        }
        let Some(parse) = parse_clean_source_file(&facts.source) else {
            continue;
        };
        for tree in parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::UseTree::cast)
        {
            if tree.star_token().is_some() {
                if let Some(module) = module_path_of(path, tree.syntax()) {
                    reexports.push((Some(module), use_tree_path(&tree), "*".to_owned()));
                }
                continue;
            }
            if tree.rename().is_some() || tree.use_tree_list().is_some() {
                continue;
            }
            let mut qualifier = use_tree_path(&tree);
            let Some(name) = qualifier.pop() else {
                continue;
            };
            if names.contains(&name)
                && let Some(module) = module_path_of(path, tree.syntax())
            {
                reexports.push((Some(module), qualifier, name));
            }
        }
    }
    // Each round adds an (alias, module) pair not seen before, and a chain
    // of re-exports passes each `use` at most once, so the rounds end; the
    // bound only guards that argument.
    for _ in 0..=reexports.len() {
        let mut added: Vec<AliasDeclaration> = Vec::new();
        for (module, qualifier, name) in &reexports {
            let glob = name == "*";
            for origin in declarations.iter().filter(|declaration| {
                !declaration.glob
                    && (glob || declaration.alias == *name)
                    && declaration.module != *module
                    && names_declaring_module(qualifier, module.as_deref(), &[], declaration)
            }) {
                // An explicit `use` of the name in the same module takes
                // precedence over a glob.
                if declarations.iter().chain(&added).any(|declaration| {
                    declaration.alias == origin.alias && declaration.module == *module
                }) || (glob
                    && reexports.iter().any(|(other, _, other_name)| {
                        other == module && *other_name == origin.alias
                    }))
                {
                    continue;
                }
                added.push(AliasDeclaration {
                    module: module.clone(),
                    in_scope: false,
                    scope: None,
                    ..origin.clone()
                });
            }
        }
        if added.is_empty() {
            break;
        }
        declarations.extend(added);
    }
}

/// The byte offset where 1-based line `line` of `text` starts.
fn line_start_offset(text: &str, line: usize) -> Option<usize> {
    if line <= 1 {
        return Some(0);
    }
    text.match_indices('\n')
        .nth(line - 2)
        .map(|(offset, _)| offset + 1)
}

/// The overrides of one trait default: the trait, the self types of its
/// overriding impls (read only when `typed_ok`) and their symbol ids.
struct Overrides<'a> {
    trait_name: &'a str,
    /// The overriding types themselves, without the aliases in `typed`.
    overriding: &'a [String],
    typed: &'a [String],
    typed_ok: bool,
    ids: &'a [&'a str],
}

impl Overrides<'_> {
    /// Whether the call of `name` at byte `at` of `masked` (the masked text
    /// of `body`) resolves to an overriding type, or has a trait-object
    /// receiver that may run an override.
    fn run_at(
        &self,
        body: &TestSummary,
        masked: &str,
        at: usize,
        name: &str,
        index: &RustIndex,
    ) -> bool {
        (self.typed_ok
            && self.typed.iter().any(|ty| {
                call_site_resolves_to_type(
                    masked,
                    at,
                    name,
                    ty,
                    Some(self.trait_name),
                    masked,
                    &body.body,
                    true,
                ) || trait_call_on_unit_value(masked, at, name, self.trait_name, ty)
                    || qualified_annotation_names(body, masked, at, ty, self.overriding, index)
                    || call_on_override_value(masked, body, at, name, self, ty, index)
                    || crate::analysis::classify::owner_pin::receiver_parameter_is_type(
                        body, masked, at, ty,
                    )
            }))
            || trait_object_call_may_run_override(
                body,
                masked,
                at,
                self.trait_name,
                self.ids,
                index,
            )
    }
}

/// #17315: whether the method call whose name starts at byte `at` of
/// `masked` (the masked text of `body`) has a plain local receiver whose
/// live `let` annotates a module-qualified path naming `ty`: `let c:
/// shapes::Square = ..` for an overriding `Square`, or `let c:
/// shapes::al::Circle = ..` where `al` declares an alias `Circle` of one of
/// `overriding`. The unqualified annotation is read by the shared receiver typing.
fn qualified_annotation_names(
    body: &TestSummary,
    masked: &str,
    at: usize,
    ty: &str,
    overriding: &[String],
    index: &RustIndex,
) -> bool {
    let Some(dot) = at
        .checked_sub(1)
        .filter(|dot| masked.as_bytes()[*dot] == b'.')
    else {
        return false;
    };
    let Some(local) = ident_ending_at(masked, dot) else {
        return false;
    };
    if masked[..dot - local.len()].trim_end().ends_with(['.', ':'])
        || super::receiver_binding_shadowed_at(&body.body, local, dot)
    {
        return false;
    }
    let Some(prefix) = masked
        .get(..at)
        .and_then(|before| before.rfind(';').map(|end| &before[..=end]))
    else {
        return false;
    };
    let Some(statement) = live_let_statement_before(prefix, masked, &body.body, local, at) else {
        return false;
    };
    let Some(annotation) = statement
        .split_once('=')
        .and_then(|(pattern, _)| pattern.split_once(':'))
        .map(|(_, annotation)| annotation.trim())
    else {
        return false;
    };
    let annotation = annotation
        .strip_prefix('&')
        .map_or(annotation, str::trim_start);
    let annotation = annotation
        .strip_prefix("mut")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(annotation, str::trim_start);
    let segments: Vec<String> = annotation
        .split("::")
        .map(|segment| segment.trim().to_owned())
        .collect();
    let Some((last, qualifier)) = segments.split_last() else {
        return false;
    };
    // A leading `::` (`::shapes::Square`) leaves an empty first segment.
    let named = qualifier
        .iter()
        .skip(usize::from(qualifier.first().is_some_and(String::is_empty)));
    if qualifier.is_empty()
        || !named.chain(std::iter::once(last)).all(|segment| {
            !segment.is_empty()
                && segment.chars().all(|character| {
                    crate::analysis::name_letter::is_settled_name_letter(character)
                        || character == '_'
                })
        })
        || last != ty
    {
        return false;
    }
    // An overriding type is declared once (`typed_ok`), so a path ending
    // in its name names it, or an alias of that name, which only refuses.
    if overriding.iter().any(|override_type| override_type == last) {
        return true;
    }
    let scan = alias_declarations(body, index, &[last.as_str()]);
    scan.declarations.iter().any(|declaration| {
        !declaration.glob
            && declaration.alias == *last
            && declaration
                .target
                .as_ref()
                .is_some_and(|target| overriding.contains(target))
            && scan
                .spelled_names_module(qualifier, declaration)
                .unwrap_or(true)
    })
}

/// The same-file functions whose calls of `name` the assertion-helper pass
/// copied onto `test` (call facts on lines outside the test's own span),
/// each as a copy of `test` whose body is the helper's text. `None` when
/// such a call sits in no indexed function of the test's file.
fn helper_bodies(test: &TestSummary, name: &str, index: &RustIndex) -> Option<Vec<TestSummary>> {
    let mut helpers: Vec<TestSummary> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for call in test.calls.iter() {
        if call.name != name || (test.start_line..=test.end_line).contains(&call.line) {
            continue;
        }
        let helper = index
            .functions()
            .iter()
            .filter(|function| {
                function.file == test.file
                    && function.start_line <= call.line
                    && call.line <= function.end_line
            })
            .min_by_key(|function| function.end_line - function.start_line)?;
        if seen.contains(&helper.id.0.as_str()) {
            continue;
        }
        seen.push(helper.id.0.as_str());
        let mut copy = test.clone();
        copy.body = helper.body.clone();
        copy.start_line = helper.start_line;
        copy.end_line = helper.end_line;
        helpers.push(copy);
    }
    Some(helpers)
}

/// #15752: whether the call at `at` has a `dyn trait_name` receiver
/// (`let s: Box<dyn Shape> = Box::new(Square(3)); s.area()`) that may run
/// one of `override_ids` rather than the default. The vtable of the boxed
/// value's type answers the call, so the default runs only when every
/// binding boxes a value of one declared type that none of the overrides
/// is for. A boxed type this cannot read, or an override whose self type is
/// not one declared type (a blanket `impl<T: Copy> Shape for T`), leaves
/// open that an override runs: a false credit is worse than a missed one.
fn trait_object_call_may_run_override(
    test: &TestSummary,
    masked: &str,
    at: usize,
    trait_name: &str,
    override_ids: &[&str],
    index: &RustIndex,
) -> bool {
    use crate::analysis::classify::owner_pin::dyn_box;
    let qualified = trait_qualified_receiver(masked, at, trait_name);
    // A place (`v[0]`, `h.s`) or a local with no readable `let` (a closure
    // or pattern parameter) as the receiver or trait-qualified argument.
    let untyped_argument = match qualified {
        Some(QualifiedReceiver::Local(receiver)) => dyn_box::receiver_is_untied(test, receiver),
        Some(QualifiedReceiver::Place) => true,
        None => dyn_box::method_receiver_is_untyped(test, masked, at),
    };
    let boxed_types = match qualified {
        Some(QualifiedReceiver::Local(receiver)) => {
            dyn_box::local_receiver_types(test, masked, receiver, at, trait_name, index)
        }
        Some(QualifiedReceiver::Place) => dyn_box::element_receiver_types(test, trait_name),
        None => dyn_box::trait_object_receiver_types(test, masked, at, trait_name, index),
    };
    let override_types: Option<Vec<String>> = override_ids
        .iter()
        .map(|id| impl_self_type_name(id).filter(|ty| declared_once(ty, index)))
        .collect();
    let Some(boxed_types) = boxed_types else {
        let Some(types) = override_types.as_deref() else {
            return false;
        };
        // An argument ripr cannot type may hold a value of any type the
        // test names; naming an overriding type leaves the override open.
        // A method-call receiver (`h.get().area()`) holds what a workspace
        // method of that name returns.
        // A local bound by a workspace call (`let t = c.clone();`) holds
        // what that function returns.
        let local = match qualified {
            Some(QualifiedReceiver::Local(receiver)) => Some(receiver),
            Some(QualifiedReceiver::Place) => None,
            None => dyn_box::method_receiver_local(masked, at),
        };
        // Types whose own impl of the trait answers a call on them, as the
        // impl spells its self type (`Holder<Circle>`, `Holder<T>`).
        let implementors: Vec<String> = index
            .functions()
            .iter()
            .filter(|function| owner_trait_name(&function.id.0).as_deref() == Some(trait_name))
            .filter(|function| {
                impl_self_type_name(&function.id.0).is_some_and(|ty| declared_once(&ty, index))
            })
            .filter_map(|function| impl_self_type_spelling(&function.id.0))
            .collect();
        // #17310: a return a generic parameter names is whatever the call
        // picks: an override when the test names one. A trait parameter or
        // an associated type (`-> Self::Out`) is picked by an impl ripr does
        // not read here, so it leaves the override open.
        let names_override = dyn_box::names_any_type(test, types);
        let returns_override = |returns: Vec<dyn_box::DeclaredReturn>| {
            returns.iter().any(|returned| {
                returned.opaque
                    || (returned.caller_generic && names_override)
                    || returned_may_run_override(&returned.ty, types, &implementors, index)
            })
        };
        return (untyped_argument && dyn_box::names_any_type(test, types))
            || (qualified.is_none()
                && returns_override(dyn_box::method_call_receiver_returns(
                    test, masked, at, index,
                )))
            || local.is_some_and(|receiver| {
                returns_override(dyn_box::local_initializer_returns(
                    test, receiver, at, index,
                ))
            });
    };
    let Some(override_types) = override_types else {
        return true;
    };
    !boxed_types.iter().all(|boxed| {
        boxed.is_some_and(|ty| {
            declared_once(ty, index) && !override_types.iter().any(|other| other == ty)
        })
    })
}

/// #15752: whether a value of the declared return type `returned` may run
/// one of `override_types`' impls. `Square`, `&Square` and `&'a mut Square`
/// name an override. A type with its own impl of the trait (`Holder<Square>`
/// beside `impl Shape for Holder<T>`, one of `implementors`) answers the
/// call itself, so a type argument it carries runs nothing. A std wrapper
/// (`Box<Square>`, `Option<Square>`, `Result<Square, E>`) is read through
/// its first type argument, so `Result<Circle, ErrorSquare>` runs `Circle`.
/// Any other type that names an override may hand it to the call.
fn returned_may_run_override(
    returned: &str,
    override_types: &[String],
    implementors: &[String],
    index: &RustIndex,
) -> bool {
    returned_may_run_override_at(returned, override_types, implementors, index, 0)
}

/// How many workspace aliases a declared return is followed through; past
/// that, it leaves the override open.
const ALIAS_HOPS: usize = 4;

fn returned_may_run_override_at(
    returned: &str,
    override_types: &[String],
    implementors: &[String],
    index: &RustIndex,
    depth: usize,
) -> bool {
    use crate::analysis::classify::owner_pin::dyn_box;
    let mut ty = returned.trim();
    loop {
        let before = ty;
        ty = ty.strip_prefix('&').map_or(ty, str::trim_start);
        if let Some(rest) = ty.strip_prefix('\'') {
            ty = rest
                .trim_start_matches(|character: char| {
                    crate::analysis::is_name_letter(character) || character == '_'
                })
                .trim_start();
        }
        if let Some(rest) = ty
            .strip_prefix("mut")
            .filter(|rest| rest.starts_with(char::is_whitespace))
        {
            ty = rest.trim_start();
        }
        if ty == before {
            break;
        }
    }
    let path = ty.split('<').next().unwrap_or(ty).trim();
    let head = path.rsplit("::").next().unwrap_or(path).trim();
    if override_types
        .iter()
        .any(|override_type| override_type == head)
    {
        return true;
    }
    // #17310: an impl for one instantiation (`impl Shape for Holder<Circle>`)
    // answers only that one; `Holder<Square>` derefs past it. An impl whose
    // arguments are not all workspace types (`Holder<T>`) covers every one.
    let returned_args = first_type_argument(ty).map(|_| type_arguments(ty));
    if implementors.iter().any(|implementor| {
        let implementor_path = implementor.split('<').next().unwrap_or(implementor).trim();
        let implementor_head = implementor_path
            .rsplit("::")
            .next()
            .unwrap_or(implementor_path);
        implementor_head.trim() == head && {
            let implementor_args = type_arguments(implementor);
            implementor_args.is_empty()
                || !implementor_args
                    .iter()
                    .all(|arg| declared_count(type_head_name(arg), index) > 0)
                || returned_args.as_ref().is_some_and(|args| {
                    args.iter()
                        .map(|arg| compact_spelling(arg))
                        .collect::<Vec<_>>()
                        == implementor_args
                            .iter()
                            .map(|arg| compact_spelling(arg))
                            .collect::<Vec<_>>()
                })
        }
    }) {
        return false;
    }
    // A std wrapper hands the call its first type argument: the value of
    // `Box<T>`, `Rc<T>`, `Arc<T>` or `Option<T>`, and the success value of
    // `Result<T, E>`. The error type of a `Result` never answers the call.
    if matches!(head, "Result" | "Option" | "Box" | "Rc" | "Arc")
        && let Some(inner) = first_type_argument(ty)
    {
        return returned_may_run_override_at(inner, override_types, implementors, index, depth);
    }
    // #17310: a workspace alias (`type Sq = Square;`) is its target. Its
    // own type arguments are not substituted into the target, so a generic
    // alias naming an override (`Ptr<Square>` for `type Ptr<T> = Box<T>`)
    // is read by that spelling first.
    if let Some(target) = alias_target(head, index) {
        return depth >= ALIAS_HOPS
            || (ty.contains('<') && dyn_box::text_names_any_type(ty, override_types))
            || returned_may_run_override_at(
                &target,
                override_types,
                implementors,
                index,
                depth + 1,
            );
    }
    dyn_box::text_names_any_type(ty, override_types)
}

/// The target type of the workspace type alias `name` (`Square` for
/// `type Sq = Square;`). Two aliases of that name with different targets
/// give the first; `None` when no alias has that name.
fn alias_target(name: &str, index: &RustIndex) -> Option<String> {
    index.files().values().find_map(|facts| {
        if !facts.source.contains(name) {
            return None;
        }
        let parse = parse_clean_source_file(&facts.source)?;
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::TypeAlias::cast)
            .filter(|item| item.name().is_some_and(|alias| alias.text() == name))
            .find_map(|item| item.ty().map(|ty| ty.syntax().text().to_string()))
    })
}

/// The self type of an impl method id as the impl spells it
/// (`Holder<Circle>` for `src/lib.rs::impl Shape for Holder<Circle>::base`).
fn impl_self_type_spelling(id: &str) -> Option<String> {
    let (_, after_for) = id.rsplit_once(" for ")?;
    let (ty, _) = after_for.rsplit_once("::")?;
    Some(ty.trim().to_owned())
}

/// The top-level type arguments of `Head<A, B>` (`A`, `B`), or none.
fn type_arguments(ty: &str) -> Vec<&str> {
    let Some(open) = ty.find('<') else {
        return Vec::new();
    };
    let bytes = ty.as_bytes();
    let mut arguments = Vec::new();
    let mut depth = 0usize;
    let mut start = open + 1;
    for (offset, &byte) in bytes.iter().enumerate().skip(open + 1) {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' if offset.checked_sub(1).and_then(|prior| bytes.get(prior)) == Some(&b'-') => {}
            b')' | b']' => depth = depth.saturating_sub(1),
            b'>' if depth == 0 => {
                arguments.push(ty[start..offset].trim());
                return arguments;
            }
            b'>' => depth -= 1,
            b',' if depth == 0 => {
                arguments.push(ty[start..offset].trim());
                start = offset + 1;
            }
            _ => {}
        }
    }
    Vec::new()
}

/// The last path segment of a type spelling before its arguments.
fn type_head_name(ty: &str) -> &str {
    let ty = ty.trim_start_matches(['&', ' ']);
    let path = ty.split('<').next().unwrap_or(ty).trim();
    path.rsplit("::").next().unwrap_or(path).trim()
}

/// The first top-level type argument of a type spelled `Head<A, ..>`, or
/// `None` when the spelling does not close cleanly.
fn first_type_argument(ty: &str) -> Option<&str> {
    let open = ty.find('<')?;
    let mut depth = 0usize;
    let bytes = ty.as_bytes();
    for (offset, &byte) in bytes.iter().enumerate().skip(open + 1) {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' if offset.checked_sub(1).and_then(|prior| bytes.get(prior)) == Some(&b'-') => {
                return None;
            }
            b'>' | b')' | b']' if depth > 0 => depth -= 1,
            b'>' | b',' if depth == 0 => {
                let inner = ty[open + 1..offset].trim();
                return (!inner.is_empty()).then_some(inner);
            }
            _ => {}
        }
    }
    None
}

/// The first argument of a trait-qualified call, read as its receiver.
enum QualifiedReceiver<'t> {
    /// A plain local or parameter: its bindings type the call.
    Local(&'t str),
    /// An indexed element or a field (`&*v[0]`, `&*h.s`): it may hold any
    /// value the test boxes as the trait object, as for `v[0].area()`.
    Place,
}

/// #15752: the receiver a trait-qualified call at byte `at` of `text`
/// passes as its first argument. The qualifier is `Shape::` (any path
/// ending in the trait) or `<dyn Shape>::`; the argument is a local
/// (`&*s`, `&**s`, `&s`, `s`, `s.as_ref()`) or a place (`&*v[0]`,
/// `&*h.s`). The value behind it is `Self`, so it types the call the way a
/// method-call receiver does.
fn trait_qualified_receiver<'t>(
    text: &'t str,
    at: usize,
    trait_name: &str,
) -> Option<QualifiedReceiver<'t>> {
    let qualifier_end = at
        .checked_sub(2)
        .filter(|end| text.get(*end..at) == Some("::"))?;
    if ident_ending_at(text, qualifier_end) != Some(trait_name)
        && !names_dyn_trait_qualifier(&text[..qualifier_end], trait_name)
    {
        return None;
    }
    let name_end = at
        + text[at..]
            .find(|character: char| {
                !(crate::analysis::is_name_letter(character) || character == '_')
            })
            .unwrap_or(text.len() - at);
    let (start, end) = first_argument_span(text, name_end)?;
    let mut argument = text[start..end].trim();
    loop {
        let before = argument;
        argument = argument.strip_prefix('&').unwrap_or(argument).trim_start();
        argument = argument.strip_prefix('*').unwrap_or(argument).trim_start();
        if let Some(rest) = argument.strip_prefix("mut")
            && rest.starts_with(char::is_whitespace)
        {
            argument = rest.trim_start();
        }
        for suffix in [".as_ref()", ".as_mut()"] {
            argument = argument
                .strip_suffix(suffix)
                .map_or(argument, str::trim_end);
        }
        if argument == before {
            break;
        }
    }
    let plain = |part: &str| {
        !part.is_empty()
            && part.chars().all(|character| {
                crate::analysis::name_letter::is_settled_name_letter(character) || character == '_'
            })
            && !part.starts_with(|character: char| character.is_ascii_digit())
    };
    if plain(argument) {
        return Some(QualifiedReceiver::Local(argument));
    }
    // `v[0]` or `h.s`: a plain local followed by an index or field.
    let head_len = argument
        .find(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .unwrap_or(argument.len());
    let rest = &argument[head_len..];
    // A named or tuple field (`h.s`, `p.0`).
    let field = rest.strip_prefix('.').is_some_and(|field| {
        field.split('.').all(|part| {
            !part.is_empty()
                && part.chars().all(|character| {
                    crate::analysis::name_letter::is_settled_name_letter(character)
                        || character == '_'
                })
        })
    });
    let indexed = rest.starts_with('[') && rest.ends_with(']');
    (plain(&argument[..head_len]) && (field || indexed)).then_some(QualifiedReceiver::Place)
}

/// Whether `before` (the text ending at a call's `::`) ends in the
/// qualifier `<dyn Shape>` or `<dyn path::Shape>` naming `trait_name`.
fn names_dyn_trait_qualifier(before: &str, trait_name: &str) -> bool {
    let Some(inner) = before.trim_end().strip_suffix('>') else {
        return false;
    };
    let Some(open) = inner.rfind('<') else {
        return false;
    };
    inner[open + 1..]
        .trim()
        .strip_prefix("dyn")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim)
        .and_then(|path| path.rsplit("::").next())
        .is_some_and(|last| last.trim() == trait_name)
}

/// `Counter::advance(&Fast)`: a trait-qualified call whose first argument is
/// the unit value of `ty`, spelled by the type's own name exactly as the
/// method-call receiver `Fast.advance()` is.
fn trait_call_on_unit_value(text: &str, at: usize, name: &str, trait_name: &str, ty: &str) -> bool {
    if at < 2
        || text.get(at - 2..at) != Some("::")
        || ident_ending_at(text, at - 2) != Some(trait_name)
    {
        return false;
    }
    let Some((start, end)) = first_argument_span(text, at + name.len()) else {
        return false;
    };
    let arg = text[start..end].trim();
    let arg = arg.strip_prefix('&').map_or(arg, str::trim_start);
    arg == ty
}

/// #17310: whether the call of `name` at byte `at` of `text` runs on a
/// value of `ty` that the receiver spells without a constructor ripr reads
/// elsewhere. The receiver is the method-call receiver or the first
/// argument of a trait- or type-qualified call (`Shape::area(&r)`,
/// `E::area(&r)`), or what a live unannotated `let` binds a plain local to
/// (`let e = E::A; e.area()`). It runs on `ty` when it is:
/// - a variant of the enum `ty` (`E::A`, `E::B(1)`, `E::C { x: 1 }`), one
///   `ty`'s declaration lists, so an associated const spelled `E::A` is not
///   taken for one;
/// - a bare `const` or `static` whose declared type is `ty` (`SQ` for
///   `const SQ: Square`) or may hold it (`const SQ: &dyn Shape`), when no
///   `let` binds that name;
/// - a receiver holding a non-ASCII identifier character
///   (`|ß: Box<Square>| ß.area()`, `aßb.area()`): ripr's receiver readers
///   take ASCII identifiers only, so such a receiver is never typed (or is
///   read as a wrong suffix) and the call fails closed.
fn call_on_override_value(
    text: &str,
    test: &TestSummary,
    at: usize,
    name: &str,
    overrides: &Overrides<'_>,
    ty: &str,
    index: &RustIndex,
) -> bool {
    let scope_body = test.body.as_str();
    let receiver = if at >= 1 && text.as_bytes().get(at - 1) == Some(&b'.') {
        text[..at - 1].trim_end()
    } else if at >= 2
        && text.get(at - 2..at) == Some("::")
        && ident_ending_at(text, at - 2)
            .is_some_and(|path| path == overrides.trait_name || path == ty)
    {
        let Some((start, end)) = first_argument_span(text, at + name.len()) else {
            return false;
        };
        let arg = text[start..end].trim();
        let arg = arg.strip_prefix('&').map_or(arg, str::trim_start);
        arg.strip_prefix("mut")
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map_or(arg, str::trim_start)
    } else {
        return false;
    };
    // `receiver` ends in the receiver expression but holds the text before
    // it too, so only its trailing identifier (read by Unicode class, as
    // the ASCII readers cannot) decides.
    let tail_start = receiver
        .char_indices()
        .rev()
        .take_while(|&(_, character)| {
            crate::analysis::is_name_letter(character) || character == '_'
        })
        .last()
        .map_or(receiver.len(), |(start, _)| start);
    if !receiver[tail_start..].is_ascii() {
        return true;
    }
    // Follow plain moves (`let t = s;`, `let t = { s };`, `let r = &s;`)
    // back to the value they hold, each read at its own `let`.
    let mut value = receiver;
    let mut site = at;
    let mut bound = false;
    for hop in 0..=MOVE_HOPS {
        let Some(initializer) = local_bound_to(text, scope_body, site, value) else {
            break;
        };
        if hop == MOVE_HOPS {
            // A chain longer than ripr follows may end at the override:
            // fail closed, as `ALIAS_HOPS` does.
            return true;
        }
        bound = true;
        value = moved_value(initializer);
        // Resolve the next hop where the moved value is written, so a block
        // tail sees the block's own bindings (`{ let s = Circle(3); s }`).
        site = (value.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
        if ident_ending_at(value, value.len()) != Some(value) {
            break;
        }
    }
    // Test-side aliases denote the override only in the test. The library
    // declaration of a projected constant uses the impl's concrete name.
    if overrides.overriding.iter().any(|original| original == ty)
        && let Some((root, projection)) = projected_const_receiver(value)
        && !mentions_let_of(scope_body, root)
        && const_or_static_has_type(root, ty, Some((test, projection)), index)
        && crate::analysis::syntax::fn_name_binding_count(scope_body, root) == Some(0)
        && crate::analysis::syntax::fn_name_binding_count(scope_body, &format!("r#{root}"))
            == Some(0)
    {
        return true;
    }
    if variant_path_type(value)
        .is_some_and(|(path_ty, variant)| path_ty == ty && enum_lists_variant(ty, variant, index))
    {
        return true;
    }
    if bound && super::literal_type_head(pointee(value)) == Some(ty) {
        return true;
    }
    // #17958: `let s = Fake;` and `let b = B::new(); let s = &b;`.
    if bound
        && (override_receivers::unit_value_of(value, ty, scope_body)
            || override_receivers::constructed_by(value, ty, index))
    {
        return true;
    }
    // A bare name ends the value text, after anything but a path or field
    // separator (`assert_eq!(SQ.area(), 7)`, `Shape::area(&SQ)`, `let t = SQ;`).
    let Some(bare) = ident_ending_at(value, value.len()) else {
        return false;
    };
    let before = value[..value.len() - bare.len()].trim_end();
    let qualified = before.ends_with("::");
    if !value.ends_with(bare)
        || before.ends_with('.')
        || (before.ends_with(':') && !qualified)
        || bare.starts_with(|c: char| c.is_ascii_digit())
        || (!qualified && mentions_let_of(scope_body, bare))
    {
        return false;
    }
    // A variant brought in by a glob of the enum (`use shapes::E::*; A`).
    (!qualified && enum_lists_variant(ty, bare, index) && glob_imports_type(ty, bare, test, index))
        // A const or static, bare or path-qualified (`SQ`, `shapes::SQ`,
        // `Square::ONE`).
        || const_or_static_has_type(bare, ty, None, index)
}

/// Whether a glob of the items of `ty` (`use shapes::E::*;`, `use E::*;`)
/// may bring its variant `variant` to `test`: one in the test's scope, or
/// one elsewhere when no const, static, fn, struct, enum or union takes
/// the variant's name, so the glob is all a bare `variant` can mean.
fn glob_imports_type(ty: &str, variant: &str, test: &TestSummary, index: &RustIndex) -> bool {
    let scan = alias_declarations(test, index, &[ty]);
    scan.declarations.iter().any(|declaration| {
        declaration.glob
            && declaration.target.as_deref() == Some(ty)
            && if declaration.in_scope {
                !scan.shadows_glob(declaration, ty, variant)
            } else {
                !item_named(variant, index)
            }
    })
}

/// Whether some workspace file declares an item named `name` that a bare
/// `name` may read: a const, static, fn, struct, enum or union.
fn item_named(name: &str, index: &RustIndex) -> bool {
    index.files().values().any(|facts| {
        if !facts.source.contains(name) {
            return false;
        }
        let masked = mask_comments_and_strings(&facts.source);
        ["const", "static", "fn", "struct", "enum", "union"]
            .iter()
            .any(|keyword| {
                masked.match_indices(keyword).any(|(at, _)| {
                    if !ident_boundary(&masked, at, at + keyword.len()) {
                        return false;
                    }
                    let rest = masked[at + keyword.len()..].trim_start();
                    let rest = rest.strip_prefix("mut ").map_or(rest, str::trim_start);
                    rest.strip_prefix(name).is_some_and(|tail| {
                        !tail.starts_with(|c: char| crate::analysis::is_name_letter(c) || c == '_')
                    })
                })
            })
    })
}

/// How many plain moves a receiver is followed back through.
const MOVE_HOPS: usize = 8;

/// The value a `let` initializer moves or borrows: `s` for `s`, `&s`,
/// `&mut s` and a block whose tail is one of those (`{ ..; s }`).
fn moved_value(initializer: &str) -> &str {
    let mut value = strip_block_label(initializer.trim());
    while let Some(inner) = value
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .filter(|_| matching_open(value.as_bytes(), value.len() - 1, b'(', b')') == Some(0))
    {
        value = inner.trim();
    }
    while let Some(inner) = value
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        let tail = crate::analysis::classify::owner_pin::dyn_box::last_statement_end(
            inner,
            0,
            inner.len(),
        )
        .unwrap_or(0);
        value = strip_block_label(inner[tail..].trim());
    }
    let value = value.strip_prefix('&').map_or(value, str::trim_start);
    let value = value
        .strip_prefix("mut")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(value, str::trim_start);
    // `&*s` reborrows what `s` points at: follow `s`.
    value.trim_start_matches(['*', ' '])
}

/// Whether a value declared `declared` answers a method call as `ty`: the
/// type itself (`Square`, `shapes::Square`), through a reference or a std
/// smart pointer (`&Square`, `Box<Square>`), or a type hidden behind
/// `dyn`/`impl` (`&dyn Shape`), which may hold it. A user type that only
/// wraps `ty` (`Holder<Square>`) answers with its own impl.
fn holds(declared: &ast::Type, ty: &str) -> bool {
    match declared {
        ast::Type::RefType(reference) => reference.ty().is_some_and(|inner| holds(&inner, ty)),
        ast::Type::ParenType(paren) => paren.ty().is_some_and(|inner| holds(&inner, ty)),
        ast::Type::DynTraitType(_) | ast::Type::ImplTraitType(_) => true,
        ast::Type::PathType(path) => {
            let Some(segment) = path.path().and_then(|path| path.segment()) else {
                return false;
            };
            let Some(name) = segment.name_ref() else {
                return false;
            };
            if name.text() == ty {
                return true;
            }
            ["Box", "Rc", "Arc"]
                .iter()
                .any(|pointer| name.text() == *pointer)
                && ast::HasGenericArgs::generic_arg_list(&segment)
                    .and_then(|args| args.generic_args().next())
                    .and_then(|arg| match arg {
                        ast::GenericArg::TypeArg(arg) => arg.ty(),
                        _ => None,
                    })
                    .is_some_and(|inner| holds(&inner, ty))
        }
        _ => false,
    }
}

/// The argument of a std smart-pointer constructor (`Box::new(Square(3))`,
/// `std::rc::Rc::new(..)`, `Arc::new(..)`), which a reborrow `&*t` or a
/// method call reaches through deref; any other `value` unchanged.
fn pointee(value: &str) -> &str {
    let Some(open) = value.find("::new(") else {
        return value;
    };
    let path = value[..open].trim_start_matches("::");
    let head = path.rsplit("::").next().unwrap_or(path);
    let std_path = path == head
        || [
            "std::boxed::",
            "std::rc::",
            "std::sync::",
            "alloc::boxed::",
            "alloc::rc::",
            "alloc::sync::",
        ]
        .iter()
        .any(|prefix| path.strip_prefix(prefix) == Some(head));
    let argument_start = open + "::new(".len();
    if !std_path
        || !matches!(head, "Box" | "Rc" | "Arc")
        || matching_open(value.as_bytes(), value.len().saturating_sub(1), b'(', b')')
            != Some(argument_start - 1)
    {
        return value;
    }
    value[argument_start..value.len() - 1].trim()
}

/// `expr` without a leading block label (`'b: { s }` reads as `{ s }`).
fn strip_block_label(expr: &str) -> &str {
    let Some(rest) = expr.strip_prefix('\'') else {
        return expr;
    };
    let label_end = rest
        .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
        .unwrap_or(rest.len());
    rest[label_end..]
        .trim_start()
        .strip_prefix(':')
        .map(str::trim_start)
        .filter(|block| block.starts_with('{'))
        .unwrap_or(expr)
}

/// Whether `body` binds `name` with a `let` anywhere.
fn mentions_let_of(body: &str, name: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    masked.match_indices("let").any(|(at, _)| {
        ident_boundary(&masked, at, at + "let".len()) && {
            let rest = masked[at + "let".len()..].trim_start();
            let rest = rest
                .strip_prefix("mut")
                .filter(|tail| tail.starts_with(char::is_whitespace))
                .map_or(rest, str::trim_start);
            rest.strip_prefix(name).is_some_and(|tail| {
                !tail.starts_with(|c: char| crate::analysis::is_name_letter(c) || c == '_')
            })
        }
    })
}

#[derive(Clone, Copy)]
enum ConstProjection {
    Whole,
    ArrayElement,
    TupleField(usize),
}

/// A literal array index, numbered tuple field, or single-name block receiver.
/// `value` also includes the text before a method receiver. Insist that the
/// name begins an expression so a field, macro or struct literal cannot borrow
/// the type of an unrelated constant with the same name.
fn projected_const_receiver(value: &str) -> Option<(&str, ConstProjection)> {
    let value = value.trim_end();
    let (name, prefix, projection) = if value.ends_with('}') {
        let open = matching_open(value.as_bytes(), value.len() - 1, b'{', b'}')?;
        let name = value[open + 1..value.len() - 1].trim();
        if ident_ending_at(name, name.len())? != name {
            return None;
        }
        (name, &value[..open], ConstProjection::Whole)
    } else {
        let (root, projection) = if value.ends_with(']') {
            let open = matching_open(value.as_bytes(), value.len() - 1, b'[', b']')?;
            value[open + 1..value.len() - 1]
                .trim()
                .parse::<usize>()
                .ok()?;
            (&value[..open], ConstProjection::ArrayElement)
        } else {
            let (root, field) = value.rsplit_once('.')?;
            (
                root,
                ConstProjection::TupleField(field.trim().parse().ok()?),
            )
        };
        let root = root.trim_end();
        let name = ident_ending_at(root, root.len())?;
        (name, &root[..root.len() - name.len()], projection)
    };
    let prefix = prefix.trim_end();
    (prefix.is_empty() || prefix.ends_with(['(', '[', '{', ',', ';', '=', '&']))
        .then_some((name, projection))
}

/// Bind the projected root to this declaration. A visible rename such as
/// `use shapes::OTHER as P` wins over the glob that brings a different `P`.
fn test_reads_projected_const(
    test: &TestSummary,
    name: &str,
    index: &RustIndex,
    path: &std::path::Path,
    item: &ra_ap_syntax::SyntaxNode,
) -> bool {
    let scope = alias_declarations(test, index, &[name]);
    let library = index.root_library_name.as_deref();
    if scope.declarations.iter().any(|declaration| {
        let alias = declaration.alias.trim_start_matches("r#");
        declaration.in_scope && (alias == name || Some(alias) == library)
    }) {
        return false;
    }
    let local = path == test.file
        && index.files().get(path).is_some_and(|file| {
            let root = item.ancestors().last().unwrap_or_else(|| item.clone());
            in_test_scope(&root, test_offset(&file.source, test), item)
        });
    let mut module = Vec::new();
    if let Some(library) = library
        && path.starts_with("src")
        && call_identity::under_tests_dir(&test.file)
        && package_prefix(&test.file).is_none()
        && !scope.local_modules.iter().any(|name| name == library)
        && let Some(parts) = module_path_of(path, item)
    {
        module.push(library.to_owned());
        module.extend(parts);
    }
    let mut named = false;
    for import in &scope.imports {
        if import.name.trim_start_matches("r#") == name {
            if module.is_empty() || import.qualifier != module {
                return false;
            }
            named = true;
        }
    }
    local || named || (!module.is_empty() && scope.globs.iter().any(|glob| glob.path == module))
}

/// Whether some workspace `const` or `static` named `name` declares a type
/// that may hold `ty` (`const SQ: Square`, `static SQ: shapes::Square`,
/// `const SQ: &dyn Shape`).
fn const_or_static_has_type(
    name: &str,
    ty: &str,
    projected: Option<(&TestSummary, ConstProjection)>,
    index: &RustIndex,
) -> bool {
    let names_ty =
        |declared: Option<ast::Type>, path: &std::path::Path, item: &ra_ap_syntax::SyntaxNode| {
            let Some((test, projection)) = projected else {
                return declared.is_some_and(|declared| holds(&declared, ty));
            };
            let selected = match (projection, declared) {
                (ConstProjection::Whole, declared) => declared,
                (ConstProjection::ArrayElement, Some(ast::Type::ArrayType(array))) => array.ty(),
                (ConstProjection::TupleField(field), Some(ast::Type::TupleType(tuple))) => {
                    tuple.fields().nth(field)
                }
                _ => None,
            };
            // A symbol imported as `Square` or an erased `dyn Shape` does not
            // identify Square's override. Require the exact local nominal type.
            selected.is_some_and(|declared| declared.syntax().text() == ty)
                && item.parent().is_some_and(|scope| {
                    scope
                        .children()
                        .filter_map(ast::Adt::cast)
                        .any(|adt| adt.name().is_some_and(|name| name.text() == ty))
                })
                && test_reads_projected_const(test, name, index, path, item)
        };
    let same_name = |candidate: &str| {
        candidate == name || (projected.is_some() && candidate.strip_prefix("r#") == Some(name))
    };
    // Every workspace const or static spelled `name`, by whether its type
    // may hold `ty`. ripr does not resolve which one a test names, so only
    // a single declaration decides: a namesake in another module proves
    // nothing about the test's scope, and the call keeps main's reading.
    let mut declarations = Vec::new();
    for (path, facts) in index.files().iter() {
        if !facts.source.contains(name) {
            continue;
        }
        let Some(parse) = parse_clean_source_file(&facts.source) else {
            continue;
        };
        let root = parse.tree().syntax().clone();
        for node in root.descendants() {
            if let Some(item) = ast::Const::cast(node.clone()) {
                if item.name().is_some_and(|n| same_name(n.text())) {
                    declarations.push(names_ty(item.ty(), path, item.syntax()));
                }
            } else if let Some(item) = ast::Static::cast(node)
                && item.name().is_some_and(|n| same_name(n.text()))
            {
                declarations.push(names_ty(item.ty(), path, item.syntax()));
            }
        }
    }
    declarations == [true]
}

/// The initializer of the live, unannotated `let` of a plain local
/// `receiver` (a method-call receiver text ending in that name) at the call
/// starting at byte `at` of `text`. `None` for any other receiver, a
/// binding ripr cannot place, or one a closure or pattern shadows.
fn local_bound_to<'t>(
    text: &'t str,
    scope_body: &str,
    at: usize,
    receiver: &str,
) -> Option<&'t str> {
    let local = ident_ending_at(receiver, receiver.len())?;
    let before = receiver[..receiver.len() - local.len()].trim_end();
    if before.ends_with(['.', ':']) || local.starts_with(|c: char| c.is_ascii_uppercase()) {
        return None;
    }
    if super::receiver_binding_shadowed_at(scope_body, local, at.saturating_sub(1)) {
        return None;
    }
    let prefix = text
        .get(..at)
        .and_then(|before| before.rfind(';').map(|end| &before[..=end]))?;
    let statement = live_let_statement_before(prefix, text, scope_body, local, at)?;
    let eq = statement.find('=')?;
    if statement[..eq].contains(':') {
        return None;
    }
    // The statement finder stops at the first `;`, which sits inside the
    // initializer when that is a block with statements of its own
    // (`let t = { let s = Circle(3); s };`). Re-read to the `;` that closes
    // the `let` at bracket depth zero.
    let start = (statement.as_ptr() as usize).checked_sub(text.as_ptr() as usize)? + eq + 1;
    let mut depth = 0usize;
    let mut end = None;
    for (offset, byte) in text.get(start..)?.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b';' if depth == 0 => {
                end = Some(start + offset);
                break;
            }
            _ => {}
        }
    }
    Some(text.get(start..end?)?.trim())
}

/// The `(type, variant)` of an expression ending in `Type::Variant`, with an
/// optional tuple or struct payload after it.
fn variant_path_type(expression: &str) -> Option<(&str, &str)> {
    let bytes = expression.as_bytes();
    let mut end = expression.len();
    if let Some(&last) = bytes.last()
        && (last == b')' || last == b'}')
    {
        let open_byte = if last == b')' { b'(' } else { b'{' };
        end = matching_open(bytes, bytes.len() - 1, open_byte, last)?;
        end = expression[..end].trim_end().len();
    }
    let variant = ident_ending_at(expression, end)?;
    let before_variant = end - variant.len();
    if expression.get(before_variant.checked_sub(2)?..before_variant) != Some("::") {
        return None;
    }
    let path_end = before_variant - 2;
    let ty = ident_ending_at(expression, path_end)?;
    let ty_start = path_end - ty.len();
    // A method-call chain (`x.E::A`) is not Rust; anything else before the
    // type (a path, an operator, a delimiter) leaves it a path expression.
    (!expression[..ty_start].trim_end().ends_with('.')).then_some((ty, variant))
}

/// Whether some workspace file declares `enum ty` with a variant `variant`.
fn enum_lists_variant(ty: &str, variant: &str, index: &RustIndex) -> bool {
    index.files().values().any(|facts| {
        facts.source.contains(ty)
            && facts.source.contains(variant)
            && parse_clean_source_file(&facts.source).is_some_and(|parse| {
                parse
                    .tree()
                    .syntax()
                    .descendants()
                    .filter_map(ast::Enum::cast)
                    .filter(|item| item.name().is_some_and(|name| name.text() == ty))
                    .filter_map(|item| item.variant_list())
                    .flat_map(|list| list.variants())
                    .any(|item| item.name().is_some_and(|name| name.text() == variant))
            })
    })
}

/// Whether every call of a trait impl method's name in `test` is a method
/// or path call on the impl's own type that an inherent method of the same
/// name and a `self` receiver on that type takes first. A test that names
/// the trait anywhere (`Shape::area(&s)`, `<Square as Shape>::area`, a
/// `dyn Shape` or `impl Shape` binding, a `S: Shape` bound) keeps the
/// relation: those spellings can dispatch through the trait.
pub(super) fn inherent_twin_takes_every_call(
    test: &TestSummary,
    owner: &FunctionSummary,
    same_name_ids: &[&str],
    index: &RustIndex,
) -> bool {
    let FunctionContainer::TraitImpl {
        trait_path,
        self_ty,
        // The matcher never reads impl generics: a generic self type is
        // already refused below, and a generic impl on a non-generic self
        // type keeps the same receiver/type/cfg/trait guards.
        impl_generics: _,
    } = &owner.item.container
    else {
        return false;
    };
    // A generic self type's inherent impl may carry bounds the receiver
    // does not meet (`impl<T: Copy> Square<T>`), so it is never read here.
    if !owner.item.has_self_param || self_ty.contains('<') {
        return false;
    }
    let (Some(base), trait_name) = (
        compact_impl_type_name(self_ty),
        impl_trait_name_from_path(trait_path),
    ) else {
        return false;
    };
    if trait_name.is_empty() {
        return false;
    }
    let twin_ids: Vec<&str> = same_name_ids
        .iter()
        .copied()
        .filter(|id| *id != owner.id.0.as_str())
        .filter(|id| id.contains("::impl ") && owner_trait_name(id).is_none())
        .filter(|id| impl_self_type_name(id).as_deref() == Some(base.as_str()))
        .collect();
    if twin_ids.is_empty() {
        return false;
    }
    // Method probing tries each receiver step (by value, `&`, `&mut`) in
    // turn, inherent before trait only within one step. A twin with the
    // owner's receiver kind is found at the owner's step and takes every
    // call. A twin with an earlier kind takes the call only when probing
    // starts at the type itself, so only for a receiver that is an owned
    // value (#15428): `(&Square(3)).area()` starts at `&Square`, where a
    // trait `&self` method is a by-value match and comes first. A twin with
    // a later kind never takes it. Its self type must be the same spelling,
    // so `impl Square<u8>` never stands for `Square<u16>`.
    let Some(owner_receiver) = receiver_kind(&owner.body) else {
        return false;
    };
    let twins: Vec<&FunctionSummary> = index
        .functions()
        .iter()
        .filter(|function| {
            twin_ids.contains(&function.id.0.as_str())
                && function.item.has_self_param
                && !is_cfg_gated(function, index)
                && declared_pub(function, index)
                && matches!(
                    &function.item.container,
                    FunctionContainer::Inherent { self_ty: other }
                        if compact_spelling(other) == compact_spelling(self_ty)
                )
        })
        .collect();
    let at_the_owner_step = twins
        .iter()
        .any(|twin| receiver_kind(&twin.body) == Some(owner_receiver));
    // A twin whose visibility is restricted (`pub(super)`, `pub(crate)`)
    // may be invisible where the test calls, and then the trait method runs.
    // The earlier-step reading is a new refusal, so it takes only a twin
    // every module can call.
    let at_an_earlier_step = twins.iter().any(|twin| {
        receiver_kind(&twin.body).is_some_and(|kind| kind < owner_receiver)
            && declared_unrestricted_pub(twin, index)
    });
    if !(at_the_owner_step || at_an_earlier_step) || !declared_once(&base, index) {
        return false;
    }
    let masked = mask_comments_and_strings(&test.body);
    if mentions_identifier(&masked, trait_name) {
        return false;
    }
    let name = owner.name.as_str();
    if !every_mention_is_a_call(&masked, name) {
        return false;
    }
    let mut sites = method_call_sites(&masked, name).peekable();
    if sites.peek().is_none() {
        return false;
    }
    sites.all(|at| {
        call_site_resolves_to_type(&masked, at, name, &base, None, &masked, &test.body, true)
            && (at_the_owner_step
                || receiver_is_an_owned_value(&masked, at, &base, &test.body, index))
    })
}

/// Whether the call at byte `at` of the masked test body `text`, already
/// resolved to the type `base`, is a path call (`Square::area(..)`, where an
/// inherent method is found before any trait's) or has a receiver that is an
/// owned `base`: the unit value, a tuple-struct constructor or struct literal
/// written in place, a call of an associated function whose one indexed
/// definition returns `Self`, or a `let` binding of one of those or one
/// annotated with the type, also inside grouping parentheses. A borrowed
/// receiver, a parenthesised binding, a call
/// whose return type is not read as owned (`fn new() -> &'static Square`)
/// and a binding this cannot read are not established as owned.
fn receiver_is_an_owned_value(
    text: &str,
    at: usize,
    base: &str,
    scope_body: &str,
    index: &RustIndex,
) -> bool {
    let bytes = text.as_bytes();
    if at >= 2 && bytes[at - 2] == b':' && bytes[at - 1] == b':' {
        return true;
    }
    if at == 0 || bytes[at - 1] != b'.' {
        return false;
    }
    if let Some(receiver) = ident_ending_at(text, at - 1) {
        if receiver == base {
            return true;
        }
        let lets = text
            .get(..at)
            .and_then(|before| before.rfind(';').map(|end| &before[..=end]))
            .unwrap_or("");
        return live_let_statement_before(lets, text, scope_body, receiver, at)
            .and_then(|statement| statement.split_once('='))
            .is_some_and(|(pattern, initializer)| {
                if pattern.contains('&') {
                    return false;
                }
                if pattern
                    .split_once(':')
                    .is_some_and(|(_, annotation)| annotation.trim() == base)
                {
                    return true;
                }
                let initializer = initializer.trim().trim_end_matches(';').trim_end();
                !initializer.starts_with('&')
                    && (initializer == base || ends_in_owned_construction(initializer, base, index))
            });
    }
    ends_in_owned_construction(&text[..at - 1], base, index)
}

/// Whether `text` ends in an expression that builds an owned `base`:
/// `Square(3)` or `Square { side: 3 }` right after the type's path, or
/// `Square::with_side(3)` where the type's one indexed `with_side` returns
/// `Self` or the type by value.
fn ends_in_owned_construction(text: &str, base: &str, index: &RustIndex) -> bool {
    let bytes = text.as_bytes();
    let mut close = text.len();
    while close > 0 && bytes[close - 1].is_ascii_whitespace() {
        close -= 1;
    }
    let Some(close) = close.checked_sub(1) else {
        return false;
    };
    let open_byte = match bytes[close] {
        b')' => b'(',
        b'}' => b'{',
        _ => return false,
    };
    let Some(open) = matching_open(bytes, close, open_byte, bytes[close]) else {
        return false;
    };
    // The callee path ends right before the opening bracket; a
    // parenthesised or block expression has none.
    let before = text[..open].trim_end();
    let path_start = before
        .char_indices()
        .rev()
        .find(|&(_, ch)| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == ':'))
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    if open_byte == b'(' && path_start == before.len() {
        return grouping_holds_an_owned_value(&text[open + 1..close], base, index);
    }
    let mut segments = before[path_start..].rsplit("::");
    let Some(last) = segments.next().filter(|segment| !segment.is_empty()) else {
        return false;
    };
    if last == base {
        return true;
    }
    open_byte == b'(' && segments.next() == Some(base) && returns_the_type_owned(base, last, index)
}

/// Whether the inside of grouping parentheses (`(Square(3))`) is one
/// expression that builds an owned `base`. A tuple, a borrow and a
/// dereference are not.
fn grouping_holds_an_owned_value(inner: &str, base: &str, index: &RustIndex) -> bool {
    let inner = inner.trim();
    let mut depth = 0usize;
    let top_level_comma = inner.bytes().any(|byte| match byte {
        b'(' | b'[' | b'{' => {
            depth += 1;
            false
        }
        b')' | b']' | b'}' => {
            depth = depth.saturating_sub(1);
            false
        }
        b',' | b';' => depth == 0,
        _ => false,
    });
    !top_level_comma
        && !inner.starts_with(['&', '*'])
        && (inner == base || ends_in_owned_construction(inner, base, index))
}

/// Whether `base::constructor(..)` evaluates to an owned `base`. Every
/// indexed associated function of that name on the type, inherent or
/// written in a trait impl, has to declare `Self` or the type as its return,
/// with nothing in front of the path: `&'static crate::Square` names the
/// type and is a borrow. More than one inherent definition is not read.
/// With none indexed, only `default` and `from` are read, as the derive or
/// impl of the standard trait whose signature returns `Self`.
fn returns_the_type_owned(base: &str, constructor: &str, index: &RustIndex) -> bool {
    let mut inherent = 0usize;
    let mut found = false;
    for function in index.functions() {
        if function.name != constructor || function.item.has_self_param {
            continue;
        }
        let (self_ty, is_inherent) = match &function.item.container {
            FunctionContainer::Inherent { self_ty } => (self_ty, true),
            FunctionContainer::TraitImpl { self_ty, .. } => (self_ty, false),
            _ => continue,
        };
        if compact_impl_type_name(self_ty).as_deref() != Some(base) {
            continue;
        }
        found = true;
        inherent += usize::from(is_inherent);
        let owned = super::super::owner_pin::declared_return_type(&function.body)
            .is_some_and(|returned| returned == "Self" || owned_path_names(&returned, base));
        if !owned {
            return false;
        }
    }
    if found {
        inherent <= 1
    } else {
        // A workspace trait may provide an associated function of that name
        // with a body (`fn default() -> &'static Square`), which the type
        // inherits from an empty impl; its return is not read here.
        matches!(constructor, "default" | "from")
            && !index.functions().iter().any(|function| {
                function.name == constructor
                    && matches!(function.item.container, FunctionContainer::Trait { .. })
            })
    }
}

/// Whether `returned` is a plain path whose last segment is `base`, with
/// only generic arguments after it.
fn owned_path_names(returned: &str, base: &str) -> bool {
    let path = returned.split('<').next().unwrap_or(returned).trim();
    !path.is_empty()
        && path.chars().all(|ch| {
            crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_' || ch == ':'
        })
        && path.rsplit("::").next() == Some(base)
}

/// Whether a function or its `impl` block carries a `cfg`-family attribute,
/// so it may be compiled out of the test build.
fn is_cfg_gated(function: &FunctionSummary, index: &RustIndex) -> bool {
    function.attrs.iter().any(|attr| attr.contains("cfg"))
        || function.impl_attrs.iter().any(|attr| attr.contains("cfg"))
        || enclosed_by_cfg(function, index)
}

/// Whether any item enclosing `function` in its file's parse (its `impl`, a
/// `mod`, or the file through an inner `#![cfg]`) carries a `cfg`-family
/// attribute. A function this cannot find in a clean parse counts as
/// enclosed: nothing establishes it is compiled in.
fn enclosed_by_cfg(function: &FunctionSummary, index: &RustIndex) -> bool {
    parsed_fn(function, index).is_none_or(|found| {
        found.syntax().ancestors().any(|node| {
            node.children()
                .filter_map(ast::Attr::cast)
                .any(|attr| attr.syntax().text().to_string().contains("cfg"))
        })
    })
}

/// Whether `function` declares a visibility (`pub`, `pub(crate)`, ..), so
/// method probing from a test outside its module can see it. A private
/// inherent twin is skipped by such callers, and the trait impl runs.
fn declared_pub(function: &FunctionSummary, index: &RustIndex) -> bool {
    parsed_fn(function, index).is_some_and(|found| found.visibility().is_some())
}

/// Whether `function` is declared plainly `pub`, with no `(crate)`,
/// `(super)`, `(self)` or `(in ..)` restriction.
pub(in crate::analysis::classify) fn declared_unrestricted_pub(
    function: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    parsed_fn(function, index).is_some_and(|found| {
        found
            .visibility()
            .is_some_and(|visibility| visibility.syntax().text() == "pub")
    })
}

/// The innermost `fn` named like `function` whose span covers its start
/// line in a clean parse of its file. `function.body` starts at the `fn`
/// token, so attributes and visibility are read from this parse.
fn parsed_fn(function: &FunctionSummary, index: &RustIndex) -> Option<ast::Fn> {
    let source = index
        .files()
        .get(&function.file)
        .map(|facts| facts.data().source.clone())?;
    let parse = parse_clean_source_file(&source)?;
    let line_of = |at: usize| {
        source
            .get(..at)
            .map_or(0, |prefix| prefix.matches('\n').count() + 1)
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|candidate| {
            candidate
                .name()
                .is_some_and(|name| name.text() == function.name.as_str())
        })
        .filter(|candidate| {
            let range = candidate.syntax().text_range();
            line_of(usize::from(range.start())) <= function.start_line
                && function.start_line <= line_of(usize::from(range.end()))
        })
        .min_by_key(|candidate| candidate.syntax().text_range().len())
}

/// [`is_cfg_gated`] for the indexed function with symbol id `id`; an id with
/// no indexed function counts as gated, since nothing establishes it.
fn candidate_cfg_gated(id: &str, test: &TestSummary, index: &RustIndex) -> bool {
    index
        .functions()
        .iter()
        .find(|function| function.id.0 == id)
        .is_none_or(|function| {
            is_cfg_gated(function, index)
                // #17958: a test double beside the test is compiled with it.
                && !override_receivers::compiled_with_test(function, test, index)
        })
}

/// Whether exactly one `struct`, `enum` or `union` named `name` is declared
/// across the indexed files (comments and strings masked), so the name
/// identifies one type.
fn declared_once(name: &str, index: &RustIndex) -> bool {
    declared_count(name, index) == 1
}

/// How many struct, enum or union declarations named `name` the workspace
/// holds.
fn declared_count(name: &str, index: &RustIndex) -> usize {
    let mut count = 0usize;
    for facts in index.files().values() {
        if !facts.source.contains(name) {
            continue;
        }
        let masked = mask_comments_and_strings(&facts.source);
        for keyword in ["struct", "enum", "union"] {
            for (at, _) in masked.match_indices(keyword) {
                if !ident_boundary(&masked, at, at + keyword.len()) {
                    continue;
                }
                let rest = masked[at + keyword.len()..].trim_start();
                if rest.strip_prefix(name).is_some_and(|tail| {
                    !tail.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
                }) {
                    count += 1;
                }
            }
        }
    }
    count
}

/// Whether `ident` appears in `text` as a whole identifier.
fn mentions_identifier(text: &str, ident: &str) -> bool {
    identifier_mentions(text, ident) > 0
}

/// How many times `ident` appears in `text` as a whole identifier.
fn identifier_mentions(text: &str, ident: &str) -> usize {
    text.match_indices(ident)
        .filter(|(at, _)| ident_boundary(text, *at, at + ident.len()))
        .count()
}

/// Whether every mention of `name` is a call: a path value such as
/// `.map(Counter::advance)` may run the owner through a receiver this
/// reading never types.
///
/// #15752 residual: a bare mention that is neither called nor reached
/// through `.` or `::` (`let area = s.area(); assert_eq!(area, 7);`) names
/// a local, field or argument, never the trait method: Rust has no way to
/// spell a trait method value without its path. It is not counted.
fn every_mention_is_a_call(text: &str, name: &str) -> bool {
    let path_mentions = text
        .match_indices(name)
        .filter(|(at, _)| ident_boundary(text, *at, at + name.len()))
        .filter(|(at, _)| !is_bare_value_mention(text, *at, name))
        .count();
    path_mentions == method_call_sites(text, name).count()
}

/// A mention at `at` with no `.` or `::` before it and no call `(` after
/// it: a local binding, a struct field label or a macro argument of that
/// name. A bare mention followed by `(` stays counted (it is a call site),
/// and so does any mention reached through a path or a receiver.
fn is_bare_value_mention(text: &str, at: usize, name: &str) -> bool {
    let before = text[..at].trim_end();
    if before.ends_with('.') || before.ends_with("::") {
        return false;
    }
    let after = text[at + name.len()..].trim_start();
    // `area!(..)` is a macro, but `area != 7` compares the local.
    let macro_call = after.starts_with('!') && !after.starts_with("!=");
    !after.starts_with('(') && !macro_call
}

/// The kind of a method's `self` receiver read from its `fn` text: by value
/// (`self`, `mut self`, `self: Self`), shared (`&self`, `&'a self`,
/// `self: &Self`) or exclusive (`&mut self`, `self: &mut Self`). The
/// parameter list is the first `(` after the name and any generic
/// parameters, so a bound's `FnMut(&u32)` is never read as it (#16352).
/// `None` for a smart-pointer receiver (`self: Box<Self>`) or a signature
/// this cannot read.
pub(super) fn receiver_kind(body: &str) -> Option<ReceiverKind> {
    let body = without_comments(body);
    let rest = parameter_list(&body)?;
    let end = rest.find([',', ')'])?;
    let receiver = rest[..end].split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((binding, ty)) = receiver.split_once(':') {
        return match binding.trim() {
            "self" | "mut self" => typed_receiver_kind(ty.trim()),
            _ => None,
        };
    }
    if receiver == "self" || receiver == "mut self" {
        return Some(ReceiverKind::Value);
    }
    match after_reference(&receiver)? {
        "self" => Some(ReceiverKind::Shared),
        "mut self" => Some(ReceiverKind::Exclusive),
        _ => None,
    }
}

/// `text` with each `//` line comment and (nested) `/* */` block comment
/// replaced by one space, so a comment between `fn`, the name, the generics
/// and the receiver never hides the parameter list. An unterminated block
/// comment drops the rest of the text, which then reads as no receiver.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match (ch, chars.peek()) {
            ('/', Some('/')) => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        break;
                    }
                }
                out.push(' ');
            }
            ('/', Some('*')) => {
                chars.next();
                let mut depth = 1usize;
                while depth > 0 {
                    match chars.next() {
                        Some('/') if chars.peek() == Some(&'*') => {
                            chars.next();
                            depth += 1;
                        }
                        Some('*') if chars.peek() == Some(&'/') => {
                            chars.next();
                            depth -= 1;
                        }
                        Some(_) => {}
                        None => return out,
                    }
                }
                out.push(' ');
            }
            _ => out.push(ch),
        }
    }
    out
}

/// The kind a typed receiver's type spells: `Self`, `&Self`, `&'a Self`,
/// `&mut Self`. Any other type (`Box<Self>`, `Rc<Self>`, `Pin<&mut Self>`)
/// is not one of the three probing steps.
fn typed_receiver_kind(ty: &str) -> Option<ReceiverKind> {
    if ty == "Self" {
        return Some(ReceiverKind::Value);
    }
    match after_reference(ty)? {
        "Self" => Some(ReceiverKind::Shared),
        "mut Self" => Some(ReceiverKind::Exclusive),
        _ => None,
    }
}

/// The text after a leading `&` and an optional lifetime, with single
/// spaces between words; `None` when `text` does not start with `&`.
fn after_reference(text: &str) -> Option<&str> {
    let after_ref = text.strip_prefix('&')?.trim_start();
    let after_lifetime = match after_ref.strip_prefix('\'') {
        Some(lifetime) => lifetime.split_once(' ').map_or("", |(_, tail)| tail),
        None => after_ref,
    };
    Some(after_lifetime.trim_start())
}

/// The text just inside a function's parameter list: past the first `fn`
/// keyword (a lexical body may start at `pub(crate)`), the name,
/// and a balanced generic parameter list, whose `->` arrows (`F: Fn(u8) ->
/// u8`) close no angle. `None` when the text does not read that way.
fn parameter_list(body: &str) -> Option<&str> {
    let keyword = body.match_indices("fn").map(|(at, _)| at).find(|&at| {
        ident_boundary(body, at, at + 2) && body[at + 2..].starts_with(char::is_whitespace)
    })?;
    let after_fn = body[keyword + 2..].trim_start();
    let name_len = after_fn
        .find(|ch: char| !(super::ident_continues(ch) || ch == '#'))
        .unwrap_or(after_fn.len());
    if name_len == 0 {
        return None;
    }
    let mut rest = after_fn[name_len..].trim_start();
    if rest.starts_with('<') {
        rest = past_generic_parameters(rest)?.trim_start();
    }
    rest.strip_prefix('(')
}

/// The text after the balanced `<...>` that `text` starts with. Brackets
/// of every kind nest, a `<` or `>` inside a `{ ... }` const block is a
/// comparison, and a `>` right after `-` is an arrow. A char literal's
/// contents are not brackets (`Marker<'>'>`), while a lifetime (`'a`) is
/// read as code. `None` when the brackets do not balance.
fn past_generic_parameters(text: &str) -> Option<&str> {
    let mut stack: Vec<char> = Vec::new();
    let mut previous = ' ';
    let mut literal_end = 0;
    for (at, ch) in text.char_indices() {
        if at < literal_end {
            continue;
        }
        if ch == '\''
            && let Some(len) = char_literal_len(&text[at..])
        {
            literal_end = at + len;
            previous = '\'';
            continue;
        }
        let in_braces = stack.last() == Some(&'{');
        match ch {
            '<' | '>' if in_braces => {}
            '<' | '(' | '[' | '{' => stack.push(ch),
            '>' if previous == '-' => {}
            '>' | ')' | ']' | '}' => {
                let open = match ch {
                    '>' => '<',
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if stack.pop()? != open {
                    return None;
                }
                if stack.is_empty() {
                    return Some(&text[at + 1..]);
                }
            }
            _ => {}
        }
        previous = ch;
    }
    None
}

/// The byte length of the char literal `text` starts with (`'x'`, `'\\''`,
/// `'\\u{3e}'`), or `None` when the quote opens a lifetime or label.
fn char_literal_len(text: &str) -> Option<usize> {
    let rest = text.strip_prefix('\'')?;
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if first == '\\' {
        let mut escaped = true;
        for (at, ch) in chars {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '\'' {
                return Some(1 + at + 1);
            } else if ch == '\n' {
                return None;
            }
        }
        return None;
    }
    let (at, close) = chars.next()?;
    (close == '\'').then_some(1 + at + 1)
}

/// Ordered as method probing tries the steps for an owned receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ReceiverKind {
    Value,
    Shared,
    Exclusive,
}

/// A type spelling with its whitespace removed.
fn compact_spelling(ty: &str) -> String {
    ty.split_whitespace().collect()
}

mod override_receivers;
#[cfg(test)]
mod tests;
