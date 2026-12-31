//! #8361: a concrete receiver for a method stub.
//!
//! A method stub used to open with `let subject: T = todo!("build the T")`
//! even when the owner's own impl shows how to build one. This module picks
//! a construction the test scope is already known to accept, in this order:
//!
//! 1. the first call in the stub's uniqueness scope (the inline test module
//!    the stub is written into) to a constructor of `T` whose arguments are
//!    all literals, copied with the same arguments — an existing `#[test]`
//!    (not `should_panic`, not a ripr stub) has already shown that this exact
//!    call compiles and runs there. The test is an item of a module (one
//!    declared inside a function, a `const` block or an impl is never
//!    collected), the call sits in no module nested in the scope, and the
//!    scope or the calling test's own body imports the owner's module or
//!    type from `super` as a plain unattributed `use`, since without it the
//!    bare name may be a prelude type such as `Vec` (#21677). The test
//!    runs the call on every pass: it carries only plain attributes (not
//!    `ignore`), and the call sits under no branch, loop, `let .. else`
//!    block or short-circuit operator, in no labeled block with an earlier
//!    `break`, and after no `return`, `?` or macro that may hide one;
//!    `donor_runs_call` lists which macros and which replaced names of
//!    macros and test attributes refuse (#21745, #23318);
//! 2. a no-argument constructor named `new`, `empty` or `default`, in that
//!    order;
//! 3. `<T as ::core::default::Default>::default()` when `T`, spelled without
//!    type arguments, has `#[derive(Default)]` and the file declares no
//!    namesake `Default` item.
//!
//! A constructor is an associated function of an inherent impl of `T`
//! (sibling of the owner's impl, same module) that takes no `self`, has no
//! type or const generics, is not `async`, `unsafe` or cfg-gated, and returns
//! `Self` or `T`. Anything else keeps the labelled `todo!()`.
//!
//! The receiver is a setup choice, not evidence: the expected value stays a
//! `todo!()`, and the line says where the construction came from so the
//! developer changes it when the case needs another state.

use super::StubScope;
use super::match_inputs::unraw;
use crate::analysis::syntax::fn_signature::local_type_derives;
use crate::analysis::syntax::{has_test_attribute, parse_clean_source_file};
use ra_ap_syntax::ast::{self, HasArgList, HasAttrs, HasGenericParams, HasName};
use ra_ap_syntax::{AstNode, TextSize};

/// How the stub builds its receiver.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ReceiverConstruction {
    /// The constructor call, spelled for the test scope (`TokenBucket::new(5)`).
    pub(super) expression: String,
    /// Where the construction came from, for the line comment and the CLI.
    pub(super) origin: ReceiverOrigin,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ReceiverOrigin {
    /// Copied from this existing function in the test scope.
    ExistingTest(String),
    /// A constructor that takes no arguments.
    NoArgumentConstructor,
    /// `Default::default()`.
    Default,
}

impl ReceiverConstruction {
    pub(super) fn comment(&self) -> String {
        match &self.origin {
            ReceiverOrigin::ExistingTest(name) => format!(
                "ripr: built like the existing test `{name}`; change it if this case needs another state"
            ),
            ReceiverOrigin::NoArgumentConstructor | ReceiverOrigin::Default => {
                "ripr: built with its no-argument constructor; change it if this case needs another state"
                    .to_string()
            }
        }
    }

    pub(super) fn origin_text(&self) -> String {
        match &self.origin {
            ReceiverOrigin::ExistingTest(name) => format!("as in the existing test `{name}`"),
            ReceiverOrigin::NoArgumentConstructor => "its no-argument constructor".to_string(),
            ReceiverOrigin::Default => "its derived `Default`".to_string(),
        }
    }
}

struct Constructor {
    name: String,
    params: usize,
}

/// The construction for the receiver of the owner at `owner_offset` in
/// `source`, or `None` when no constructor is established. `type_path` is
/// the self type as the test spells it, without generic arguments.
pub(super) fn receiver_construction(
    source: &str,
    owner_offset: usize,
    type_path: &str,
    scope: &StubScope<'_>,
) -> Option<ReceiverConstruction> {
    let parse = parse_clean_source_file(source)?;
    let offset = TextSize::try_from(owner_offset).ok()?;
    let owner = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.syntax().text_range().contains_inclusive(offset))
        .max_by_key(|function| function.syntax().text_range().start())?;
    let owner_impl = owner
        .syntax()
        .parent()
        .and_then(ast::AssocItemList::cast)?
        .syntax()
        .parent()
        .and_then(ast::Impl::cast)?;
    let self_ty = normalized(&owner_impl.self_ty()?.syntax().text().to_string());
    let base_name = self_ty.split('<').next().unwrap_or(&self_ty).to_string();
    if base_name.is_empty() || base_name.contains("::") || base_name.contains('&') {
        return None;
    }
    let constructors = constructors_of(&owner_impl, &self_ty, &base_name)?;

    // A scope that declares or imports another item named like the type
    // binds that name in the test module, so neither a copied call nor a
    // fallback would reach the owner's type (#14825 review).
    if scope_shadows(scope, &base_name) {
        return None;
    }
    if let Some(found) = reused_call(scope, &base_name, &constructors) {
        return Some(found.with_path(type_path));
    }
    let no_argument = constructors
        .iter()
        .filter(|candidate| {
            candidate.params == 0 && NEUTRAL_CONSTRUCTORS.contains(&candidate.name.as_str())
        })
        .min_by_key(|candidate| {
            NEUTRAL_CONSTRUCTORS
                .iter()
                .position(|name| *name == candidate.name)
        });
    if let Some(candidate) = no_argument {
        return Some(ReceiverConstruction {
            expression: format!("{type_path}::{}()", candidate.name),
            origin: ReceiverOrigin::NoArgumentConstructor,
        });
    }
    // A generic type's derived `Default` carries bounds on its arguments the
    // stub cannot check, so only a type spelled without arguments qualifies.
    // Only a `#[derive(Default)]` counts, in a file that declares or imports
    // no item of its own named `Default` (a namesake trait has no
    // `default()`). The call names the standard trait in full, so an
    // inherent `default(..)` taking arguments cannot capture it (#14825).
    let has_default = self_ty == base_name
        && !declares_default_namesake(&parse)
        && local_type_derives(source, &base_name)
            .is_some_and(|traits| traits.iter().any(|name| name == "Default"));
    has_default.then(|| ReceiverConstruction {
        expression: format!("<{type_path} as ::core::default::Default>::default()"),
        origin: ReceiverOrigin::Default,
    })
}

/// The constructors of the owner's type: associated functions of the
/// inherent impls beside `owner_impl` that the module docs admit.
fn constructors_of(
    owner_impl: &ast::Impl,
    self_ty: &str,
    base_name: &str,
) -> Option<Vec<Constructor>> {
    let container = owner_impl.syntax().parent()?;
    let constructors = container
        .children()
        .filter_map(ast::Impl::cast)
        .filter(|candidate| {
            candidate.trait_().is_none()
                && lifetime_generics_only(candidate)
                && !has_cfg(candidate.attrs())
                && candidate
                    .self_ty()
                    .is_some_and(|ty| normalized(&ty.syntax().text().to_string()) == self_ty)
        })
        .filter_map(|candidate| candidate.assoc_item_list())
        .flat_map(|items| items.assoc_items())
        .filter_map(|item| match item {
            ast::AssocItem::Fn(function) => Some(function),
            _ => None,
        })
        .filter_map(|function| constructor(&function, self_ty, base_name))
        .collect();
    Some(constructors)
}

/// The names of the functions that return `owner_impl`'s own type, so a
/// local bound from `Type::name(..)` is a value of that type.
pub(super) fn constructor_names(owner_impl: &ast::Impl, base_name: &str) -> Vec<String> {
    owner_impl
        .self_ty()
        .and_then(|ty| {
            let self_ty = normalized(&ty.syntax().text().to_string());
            constructors_of(owner_impl, &self_ty, base_name)
        })
        .unwrap_or_default()
        .into_iter()
        .map(|candidate| candidate.name)
        .collect()
}

/// No-argument constructors whose names promise a neutral value, in
/// preference order. `connect()` or `from_env()` are not neutral setup.
const NEUTRAL_CONSTRUCTORS: [&str; 3] = ["new", "empty", "default"];

struct Reused {
    constructor: String,
    arguments: Vec<String>,
    test: String,
}

impl Reused {
    fn with_path(self, type_path: &str) -> ReceiverConstruction {
        ReceiverConstruction {
            expression: format!(
                "{type_path}::{}({})",
                self.constructor,
                self.arguments.join(", ")
            ),
            origin: ReceiverOrigin::ExistingTest(self.test),
        }
    }
}

/// The first call in the scope to `Type::ctor(literal, ...)` with the
/// constructor's arity, inside a `#[test]` function that is not
/// `should_panic` and is not a ripr stub (#14825 review: reusing a stub's own
/// receiver would change its comment on the next run and break the
/// already-written check), and not under `cfg`.
fn reused_call(
    scope: &StubScope<'_>,
    base_name: &str,
    constructors: &[Constructor],
) -> Option<Reused> {
    if constructors.is_empty() || scope.range.is_empty() {
        return None;
    }
    let parse = parse_clean_source_file(scope.parse_unit)?;
    let start = TextSize::try_from(scope.range.start).ok()?;
    let end = TextSize::try_from(scope.range.end).ok()?;
    // Without an import of the owner's module a bare `Type::new(..)` in an
    // existing test may be a prelude item of the same name (`Vec`,
    // `String`), so its arguments were never passed to this type (#21677).
    // The import is the module's own, or a statement of the calling test.
    let module_imports = scope_imports_owner(scope, base_name);
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|call| {
            let range = call.syntax().text_range();
            range.start() >= start && range.end() <= end
        })
        // Neither import reaches a module nested in the test module or in
        // a test body, where the bare name is the prelude's again.
        .filter(|call| {
            !call
                .syntax()
                .ancestors()
                .take_while(|ancestor| {
                    let range = ancestor.text_range();
                    range.start() >= start && range.end() <= end
                })
                .any(|ancestor| ast::Module::can_cast(ancestor.kind()))
        })
        .filter(|call| module_imports || test_body_imports_owner(call.syntax(), base_name))
        .find_map(|call| {
            let ast::Expr::PathExpr(callee) = call.expr()? else {
                return None;
            };
            let path = callee.path()?;
            let qualifier = path.qualifier()?;
            if qualifier.qualifier().is_some()
                || normalized(&qualifier.syntax().text().to_string()) != base_name
            {
                return None;
            }
            let name = path.segment()?.name_ref()?.text().to_string();
            let arguments: Vec<String> = call
                .arg_list()?
                .args()
                .map(|arg| literal_argument(&arg))
                .collect::<Option<_>>()?;
            constructors
                .iter()
                .find(|candidate| candidate.name == name && candidate.params == arguments.len())?;
            let test = proven_test_call(call.syntax(), start, end)?;
            if !donor_runs_call(call.syntax()) {
                return None;
            }
            Some(Reused {
                constructor: name,
                arguments,
                test,
            })
        })
}

/// Whether the test around `call` runs it on every pass (#21745):
///
/// - the test carries only the plain attributes the input copy accepts (so
///   an ignored test, which is collected but not run, and a harness
///   attribute such as `#[tokio::test]` take no copy);
/// - the call sits under no `if`, `match`, loop, `let .. else` block or
///   short-circuit operator, and in no labeled block with a `break` before
///   it (a `break` elsewhere cannot skip the call);
/// - no `return` or `?` comes before it, one inside a macro's tokens
///   included (`leaves_before`, shared with the input copy);
/// - every macro before it, and every macro called in its tokens, is an
///   unqualified standard one, since any other may expand to an early
///   `return`;
/// - the file leaves those macros and the test's attributes as the standard
///   ones: it defines no macro of one of those macros' names, no `use` path
///   or rename in it ends in one of the macros' or attributes' names, and
///   it has no `#[macro_use]` when a macro comes before the call. A glob
///   import and another file's macros are not read.
fn donor_runs_call(call: &ra_ap_syntax::SyntaxNode) -> bool {
    use super::reused_inputs::{
        PLAIN_TEST_ATTRIBUTES, STANDARD_MACROS, leaves_before, standard_names_replaced,
    };
    use ra_ap_syntax::SyntaxKind;
    let Some(function) = call.ancestors().find_map(ast::Fn::cast) else {
        return false;
    };
    if !function
        .attrs()
        .all(|attr| attr_named(&attr, &PLAIN_TEST_ATTRIBUTES))
    {
        return false;
    }
    let before_call = |range: ra_ap_syntax::TextRange| range.end() <= call.text_range().start();
    let conditional = call
        .ancestors()
        .take_while(|ancestor| !ast::Fn::can_cast(ancestor.kind()))
        .any(|ancestor| {
            let skippable_block = ancestor.kind() == SyntaxKind::BLOCK_EXPR
                && ancestor
                    .children()
                    .any(|child| child.kind() == SyntaxKind::LABEL)
                && ancestor.descendants_with_tokens().any(|inner| {
                    inner.kind() == SyntaxKind::BREAK_KW && before_call(inner.text_range())
                });
            skippable_block
                || matches!(
                    ancestor.kind(),
                    SyntaxKind::IF_EXPR
                        | SyntaxKind::MATCH_EXPR
                        | SyntaxKind::WHILE_EXPR
                        | SyntaxKind::FOR_EXPR
                        | SyntaxKind::LOOP_EXPR
                        | SyntaxKind::LET_ELSE
                )
                || ast::BinExpr::cast(ancestor).is_some_and(|binary| {
                    matches!(binary.op_kind(), Some(ast::BinaryOp::LogicOp(_)))
                })
        });
    if conditional || leaves_before(&function, call) {
        return false;
    }
    // Every macro before the call is a standard one, and so is every macro
    // called in its tokens; `relied` collects their names.
    let mut relied: Vec<String> = Vec::new();
    let earlier_macros = function
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|earlier| before_call(earlier.syntax().text_range()));
    for earlier in earlier_macros {
        let Some(name) = earlier
            .path()
            .filter(|path| path.qualifier().is_none())
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .map(|name| unraw(name.text()).to_string())
            .filter(|name| STANDARD_MACROS.contains(&name.as_str()))
        else {
            return false;
        };
        relied.push(name);
        if !earlier
            .token_tree()
            .is_none_or(|tree| standard_macros_in_tokens(&tree, &mut relied))
        {
            return false;
        }
    }
    // The file must leave those macros and the test's own attributes as the
    // standard ones: a `use tokio::test;` turns a bare `#[test]` into a
    // harness attribute, and a local `println!` may return.
    let attributes: Vec<String> = function
        .attrs()
        .filter_map(|attr| attr.meta().and_then(|meta| meta.simple_name()))
        .map(|name| name.to_string())
        .collect();
    call.ancestors()
        .last()
        .and_then(ast::SourceFile::cast)
        .is_some_and(|file| {
            !standard_names_replaced(
                &file,
                &|name| relied.iter().any(|used| used == name),
                &|name| attributes.iter().any(|carried| carried == name),
                !relied.is_empty(),
            )
        })
}

/// Reads the macro calls spelled in a macro's tokens (a name, `!`, then an
/// opening delimiter, so `a != b` and `!ready` are none) into `names`.
/// `false` when one is not an unqualified standard macro, or the tokens
/// hold a `macro_rules!`.
fn standard_macros_in_tokens(tree: &ast::TokenTree, names: &mut Vec<String>) -> bool {
    use super::reused_inputs::STANDARD_MACROS;
    use ra_ap_syntax::SyntaxKind;
    let tokens: Vec<ra_ap_syntax::SyntaxToken> = tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    for (index, name) in tokens.iter().enumerate() {
        let (Some(bang), Some(open)) = (tokens.get(index + 1), tokens.get(index + 2)) else {
            break;
        };
        // `::` before the name: one token, or two adjacent `:` tokens (a
        // single `:` is a field or type separator, as in `S { v: vec![1] }`).
        let before = |back: usize| index.checked_sub(back).and_then(|at| tokens.get(at));
        let after_path = match (before(2), before(1)) {
            (_, Some(last)) if last.kind() == SyntaxKind::COLON2 => true,
            (Some(first), Some(last)) => {
                first.kind() == SyntaxKind::COLON
                    && last.kind() == SyntaxKind::COLON
                    && first.text_range().end() == last.text_range().start()
            }
            _ => false,
        };
        if bang.kind() != SyntaxKind::BANG {
            continue;
        }
        // `macro_rules! name { .. }` has a name where a call has a delimiter.
        if name.kind() == SyntaxKind::IDENT && name.text() == "macro_rules" {
            return false;
        }
        if !matches!(
            open.kind(),
            SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY
        ) {
            continue;
        }
        match name.kind() {
            SyntaxKind::IDENT => {
                let called = unraw(name.text());
                if after_path || !STANDARD_MACROS.contains(&called) {
                    return false;
                }
                names.push(called.to_string());
            }
            // `try!(..)` of the 2015 edition returns early, and the other
            // keywords name macros in older editions.
            SyntaxKind::TRY_KW
            | SyntaxKind::GEN_KW
            | SyntaxKind::ASYNC_KW
            | SyntaxKind::AWAIT_KW
            | SyntaxKind::DYN_KW => return false,
            _ => {}
        }
    }
    true
}

/// The name of the `#[test]` function whose own body runs `node` to
/// completion: `node` lies inside `start..end`, not in a closure or an
/// `async` block (a `catch_unwind` or a lazy combinator may never finish
/// it), not under `cfg` (it may never be compiled, #14825 review), and the
/// test is neither `should_panic` nor a ripr stub (#14825 review: reusing a
/// stub's own values would change its text on the next run).
pub(super) fn proven_test_call(
    node: &ra_ap_syntax::SyntaxNode,
    start: TextSize,
    end: TextSize,
) -> Option<String> {
    let range = node.text_range();
    if range.start() < start || range.end() > end {
        return None;
    }
    let in_scope = |node: &ra_ap_syntax::SyntaxNode| {
        let range = node.text_range();
        range.start() >= start && range.end() <= end
    };
    if node
        .ancestors()
        .take_while(|node| !ast::Fn::can_cast(node.kind()))
        .any(|node| {
            ast::ClosureExpr::can_cast(node.kind())
                || ast::BlockExpr::cast(node).is_some_and(|block| block.async_token().is_some())
        })
    {
        return None;
    }
    if node
        .ancestors()
        .take_while(|node| in_scope(node))
        .filter_map(ast::AnyHasAttrs::cast)
        .any(|owner| has_cfg(owner.attrs()))
    {
        return None;
    }
    let function = node.ancestors().find_map(ast::Fn::cast)?;
    // A `#[test]` function inside another function, a `const` block or an
    // impl is not collected by the test harness, so it never runs (#21677).
    // The same holds for a module declared inside one of those, so every
    // ancestor of the function is a module, its item list or the file.
    let module_item = function.syntax().ancestors().skip(1).all(|ancestor| {
        ast::ItemList::can_cast(ancestor.kind())
            || ast::Module::can_cast(ancestor.kind())
            || ast::SourceFile::can_cast(ancestor.kind())
    });
    if !module_item {
        return None;
    }
    if !has_test_attribute(&function)
        || function
            .attrs()
            .any(|attr| attr_named(&attr, &["should_panic"]))
        || is_ripr_stub(&function)
    {
        return None;
    }
    Some(function.name()?.text().to_string())
}

/// Whether the stub scope declares an item, or imports a name, that could
/// bind `base_name` to something other than the owner's type, including
/// through a glob. Only `use super::Type;` and `use super::*;` outside any
/// nested module (the owner sits in that module's parent, since an owner
/// in a nested module is refused earlier) are known to name the owner.
/// An unparsed scope counts as shadowing.
pub(super) fn scope_shadows(scope: &StubScope<'_>, base_name: &str) -> bool {
    if scope.range.is_empty() {
        return false;
    }
    let Some(parse) = parse_clean_source_file(scope.parse_unit) else {
        return true;
    };
    let (Ok(start), Ok(end)) = (
        TextSize::try_from(scope.range.start),
        TextSize::try_from(scope.range.end),
    ) else {
        return true;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter(|node| {
            let range = node.text_range();
            range.start() >= start && range.end() <= end
        })
        .any(|node| {
            if let Some(rename) = ast::Rename::cast(node.clone()) {
                return rename
                    .name()
                    .is_some_and(|name| unraw(name.text()) == unraw(base_name));
            }
            if let Some(tree) = ast::UseTree::cast(node.clone()) {
                let names_base = tree
                    .path()
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|name| unraw(name.text()) == unraw(base_name));
                let glob = tree.star_token().is_some();
                // `use other::Type::{self};` binds `Type` through the group's
                // own path, which the `self` leaf does not spell.
                let names_self = |leaf: &ast::UseTree| {
                    leaf.use_tree_list().is_none()
                        && leaf.rename().is_none()
                        && leaf.syntax().text().to_string().trim() == "self"
                };
                let self_group = names_base
                    && tree
                        .use_tree_list()
                        .is_some_and(|list| list.use_trees().any(|leaf| names_self(&leaf)));
                if !self_group && (tree.use_tree_list().is_some() || !(names_base || glob)) {
                    return false;
                }
                // A glob can import the name too. Only `use super::*;` or
                // `use super::Type;` in the test module (or a function body
                // in it, as a written stub has) reaches the owner's module;
                // inside a nested module `super` means something else
                // (#14825 review).
                let owner_path = if glob {
                    "super".to_string()
                } else {
                    format!("super::{base_name}")
                };
                let top_level = !tree
                    .syntax()
                    .ancestors()
                    .take_while(|ancestor| {
                        let range = ancestor.text_range();
                        range.start() >= start && range.end() <= end
                    })
                    .any(|ancestor| ast::Module::can_cast(ancestor.kind()));
                return !(tree.rename().is_none()
                    && top_level
                    && full_use_path(&tree) == owner_path);
            }
            ast::Item::cast(node).is_some_and(|item| {
                // An item-position macro call can emit an item of any name
                // (its definition may sit outside the scope), and `include!`
                // hides what it pulls in, so any one may rebind the name for
                // existing tests. A macro in expression or statement position
                // (`assert!`, `vec!`) is not an item here (#14982 review).
                if let ast::Item::MacroCall(call) = &item {
                    return call.syntax().parent().is_some_and(|parent| {
                        matches!(
                            parent.kind(),
                            ra_ap_syntax::SyntaxKind::ITEM_LIST
                                | ra_ap_syntax::SyntaxKind::SOURCE_FILE
                        )
                    });
                }
                if matches!(item, ast::Item::MacroRules(_) | ast::Item::MacroDef(_)) {
                    return mentions_ident(item.syntax(), base_name);
                }
                let name = match &item {
                    ast::Item::ExternCrate(it) => it
                        .name_ref()
                        .filter(|_| it.rename().is_none())
                        .map(|name| name.text().to_string()),
                    ast::Item::Module(it) => it.name().map(|name| name.text().to_string()),
                    ast::Item::Struct(it) => it.name().map(|name| name.text().to_string()),
                    ast::Item::Enum(it) => it.name().map(|name| name.text().to_string()),
                    ast::Item::Union(it) => it.name().map(|name| name.text().to_string()),
                    ast::Item::TypeAlias(it) => it.name().map(|name| name.text().to_string()),
                    ast::Item::Trait(it) => it.name().map(|name| name.text().to_string()),
                    _ => None,
                };
                name.is_some_and(|name| unraw(&name) == unraw(base_name))
            })
        })
}

/// Whether the stub scope itself imports the owner's module or `base_name`
/// from it: `use super::*;`, `use super::Type;` or `use super::Type::{self};`
/// as a plain item of the module. Without one, a bare `Type` in an existing test
/// may be a prelude item of the same name (`Vec`, `Option`), which no
/// shadowing declaration shows.
pub(super) fn scope_imports_owner(scope: &StubScope<'_>, base_name: &str) -> bool {
    let Some(parse) = parse_clean_source_file(scope.parse_unit) else {
        return false;
    };
    let (Ok(start), Ok(end)) = (
        TextSize::try_from(scope.range.start),
        TextSize::try_from(scope.range.end),
    ) else {
        return false;
    };
    let in_scope = |node: &ra_ap_syntax::SyntaxNode| {
        let range = node.text_range();
        range.start() >= start && range.end() <= end
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter(|node| in_scope(node))
        .filter_map(ast::UseTree::cast)
        .any(|tree| {
            // Only an import that is an item of the module itself reaches
            // every test in it: one inside a function body, a block or a
            // nested module does not, and one under an attribute (`cfg`)
            // may not be compiled.
            let nested = tree
                .syntax()
                .ancestors()
                .take_while(|ancestor| in_scope(ancestor))
                .any(|ancestor| {
                    ast::Module::can_cast(ancestor.kind())
                        || ast::Fn::can_cast(ancestor.kind())
                        || ast::BlockExpr::can_cast(ancestor.kind())
                });
            let attributed = tree
                .syntax()
                .ancestors()
                .find_map(ast::Use::cast)
                .is_none_or(|item| item.attrs().next().is_some());
            !nested && !attributed && use_tree_names_owner(&tree, base_name)
        })
}

/// Whether `tree` is `super::*`, `super::Type` or `super::Type::{self}`
/// for the owner's `base_name`, with no rename.
fn use_tree_names_owner(tree: &ast::UseTree, base_name: &str) -> bool {
    if tree.rename().is_some() {
        return false;
    }
    let path = full_use_path(tree);
    if tree.star_token().is_some() {
        return path == "super";
    }
    let names_owner = path == format!("super::{base_name}");
    match tree.use_tree_list() {
        None => names_owner,
        Some(list) => {
            names_owner
                && list.use_trees().any(|leaf| {
                    leaf.use_tree_list().is_none()
                        && leaf.rename().is_none()
                        && leaf.syntax().text().to_string().trim() == "self"
                })
        }
    }
}

/// Whether the `#[test]` function running `node` imports the owner's module
/// or `base_name` itself, as a plain unattributed `use` statement of its own
/// body: that import reaches every call in the body, as the module-level
/// one reaches every test.
fn test_body_imports_owner(node: &ra_ap_syntax::SyntaxNode, base_name: &str) -> bool {
    let Some(body) = node
        .ancestors()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.body())
        .and_then(|body| body.stmt_list())
    else {
        return false;
    };
    body.statements().any(|statement| {
        let ast::Stmt::Item(ast::Item::Use(item)) = statement else {
            return false;
        };
        item.attrs().next().is_none()
            && item
                .use_tree()
                .is_some_and(|tree| use_tree_names_owner(&tree, base_name))
    })
}

/// Whether any identifier token under `node` is `name`.
fn mentions_ident(node: &ra_ap_syntax::SyntaxNode, name: &str) -> bool {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| {
            token.kind() == ra_ap_syntax::SyntaxKind::IDENT && unraw(token.text()) == unraw(name)
        })
}

/// A function ripr wrote: its body still holds a `ripr:` fill-in or the
/// receiver comment ripr writes.
pub(super) fn is_ripr_stub(function: &ast::Fn) -> bool {
    let text = function.syntax().text().to_string();
    text.contains("todo!(\"ripr:") || text.contains("// ripr: built ")
}

/// A literal argument (`5`, `"w"`, `true`, `-3`, `1.5`) as written.
pub(super) fn literal_argument(arg: &ast::Expr) -> Option<String> {
    // The copied text is printed to the terminal on the `Receiver:` line.
    if arg
        .syntax()
        .text()
        .to_string()
        .chars()
        .any(char::is_control)
    {
        return None;
    }
    match arg {
        ast::Expr::Literal(_) => Some(arg.syntax().text().to_string()),
        ast::Expr::PrefixExpr(prefix)
            if prefix.op_kind() == Some(ast::UnaryOp::Neg)
                && matches!(prefix.expr(), Some(ast::Expr::Literal(_))) =>
        {
            Some(normalized(&arg.syntax().text().to_string()))
        }
        _ => None,
    }
}

fn constructor(function: &ast::Fn, self_ty: &str, base_name: &str) -> Option<Constructor> {
    if function.async_token().is_some()
        || function.unsafe_token().is_some()
        || function.body().is_none()
        || function.generic_param_list().is_some()
        || has_cfg(function.attrs())
    {
        return None;
    }
    let params = function.param_list()?;
    if params.self_param().is_some() {
        return None;
    }
    let returns = normalized(&function.ret_type()?.ty()?.syntax().text().to_string());
    if returns != "Self" && returns != self_ty && returns != base_name {
        return None;
    }
    Some(Constructor {
        name: function.name()?.text().to_string(),
        params: params.params().count(),
    })
}

fn lifetime_generics_only(item: &ast::Impl) -> bool {
    item.generic_param_list().is_none_or(|list| {
        list.generic_params()
            .all(|param| matches!(param, ast::GenericParam::LifetimeParam(_)))
    })
}

fn has_cfg(mut attrs: ast::AstChildren<ast::Attr>) -> bool {
    attrs.any(|attr| attr_named(&attr, &["cfg", "cfg_attr"]))
}

/// Whether the file declares, or imports under that name, any item called
/// `Default`, which would make a derived `Default` ambiguous.
fn declares_default_namesake(parse: &ra_ap_syntax::Parse<ast::SourceFile>) -> bool {
    parse.tree().syntax().descendants().any(|node| {
        if let Some(rename) = ast::Rename::cast(node.clone()) {
            return rename.name().is_some_and(|name| name.text() == "Default");
        }
        if let Some(tree) = ast::UseTree::cast(node.clone()) {
            // `use other::Default;` (a last segment with no rename or glob).
            return tree.rename().is_none()
                && tree.use_tree_list().is_none()
                && tree.star_token().is_none()
                && tree
                    .path()
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|name| name.text() == "Default")
                && !matches!(
                    full_use_path(&tree).trim_start_matches("::"),
                    "std::default::Default" | "core::default::Default"
                );
        }
        ast::Item::cast(node).is_some_and(|item| {
            let name = match &item {
                ast::Item::Trait(it) => it.name(),
                ast::Item::Struct(it) => it.name(),
                ast::Item::Enum(it) => it.name(),
                ast::Item::Union(it) => it.name(),
                ast::Item::TypeAlias(it) => it.name(),
                ast::Item::MacroRules(it) => it.name(),
                ast::Item::Fn(it) => it.name(),
                _ => None,
            };
            name.is_some_and(|name| name.text() == "Default")
        })
    })
}

/// The whole path a use tree imports, joining the prefixes of the trees it
/// is nested in (`use std::{default::Default}` gives `std::default::Default`).
pub(super) fn full_use_path(tree: &ast::UseTree) -> String {
    let mut segments = Vec::new();
    let mut current = Some(tree.clone());
    while let Some(node) = current {
        if let Some(path) = node.path() {
            segments.push(normalized(&path.syntax().text().to_string()));
        }
        current = node
            .syntax()
            .parent()
            .and_then(ast::UseTreeList::cast)
            .and_then(|list| list.syntax().parent())
            .and_then(ast::UseTree::cast);
    }
    segments.reverse();
    segments.join("::")
}

/// Whether the attribute's single-segment path is one of `names`.
fn attr_named(attr: &ast::Attr, names: &[&str]) -> bool {
    attr.meta()
        .and_then(|meta| meta.simple_name())
        .is_some_and(|name| names.contains(&name.as_str()))
}

fn normalized(text: &str) -> String {
    text.split_whitespace().collect()
}
