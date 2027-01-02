//! #8361: the other inputs of a boundary stub, copied from an existing test.
//!
//! A boundary stub writes the inputs the changed comparison reads (`rate_bps =
//! 10_000` for `rate_bps >= 10_000`). The owner's other parameters used to
//! stay `todo!("ripr: choose `amount`")` even when an existing test in the
//! same inline module already calls the owner with literals. This module
//! copies those literals for the parameters the boundary leaves open:
//!
//! - the owner is a free function or a method or associated function of an
//!   inherent impl, and the stub goes into an existing inline test module,
//!   or, for a crate-root free function, onto the end of an existing
//!   `tests/` file that provably names it (see `integration_reach`);
//! - the call is the first one in that module, in source order, that targets
//!   the owner (see `Target`), with exactly one literal argument per parameter
//!   (`5`, `-3`, `"w"`, `true`, `1.5`), authored at the top level of the
//!   test's own body: a statement or `let` initializer, or an asserted
//!   operand (not a message argument) of a statement `assert!`, `assert_eq!`
//!   or `assert_ne!`, with no `return` or `?` before it;
//! - it sits in a `#[test]` function that is not `should_panic`, `ignore` or
//!   a ripr stub and has only plain attributes, outside closures, `async`
//!   blocks and `cfg`, and the module (inside or on it) carries no attribute
//!   or derive macro;
//! - nothing in the module declares, imports or renames another item or
//!   binding of the owner's name (for a method or associated function, of
//!   its type's name);
//! - the module calls only standard macros (`assert_eq!`, `vec!`,
//!   `println!` and the like), since any other macro or `include!` may emit
//!   a function of the owner's name, and the file defines, imports or
//!   `#[macro_use]`s no macro of a standard macro's name;
//! - each copied literal fits its parameter's declared type as written, so
//!   the stub compiles even if a macro this file cannot see changed what the
//!   test's call meant;
//! - the copied values do not steer the owner away from the statement
//!   holding the changed comparison (see `reaches_seam`); an earlier guard
//!   on the written inputs alone is outside this check.
//!
//! The copied values are setup, not evidence: the stub says which test they
//! came from, and the expected value stays a `todo!()`.

use super::StubScope;
use super::expected_value::condition_value;
use super::match_inputs::{parse_integer, unraw};
use super::receiver::{
    constructor_names, is_ripr_stub, literal_argument, proven_test_call, scope_imports_owner,
    scope_shadows,
};
use crate::analysis::syntax::fn_signature::{OwnerContainer, OwnerReceiver, OwnerSignature};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::ast::{
    self, HasArgList, HasAttrs, HasGenericArgs, HasGenericParams, HasName, HasVisibility,
};
use ra_ap_syntax::{AstNode, AstToken, SourceFile, SyntaxKind, SyntaxNode, TextSize};

/// The assertion macros whose asserted operands are evaluated on every pass.
const ASSERTIONS: [&str; 3] = ["assert", "assert_eq", "assert_ne"];

/// Attributes a copied-from test may carry: none rewrites or skips its body.
pub(super) const PLAIN_TEST_ATTRIBUTES: [&str; 6] =
    ["test", "allow", "expect", "warn", "deny", "doc"];

/// Attributes any item in the test module may carry without blocking the
/// copy: the plain test attributes, `cfg`, `should_panic`, `ignore`, and
/// `derive` of standard traits. An attribute or derive macro of any other
/// name may emit a function of the owner's name.
const MODULE_ATTRIBUTES: [&str; 4] = ["cfg", "should_panic", "ignore", "derive"];

/// The attributes that leave an owner's body as written.
const OWNER_ATTRIBUTES: [&str; 8] = [
    "allow", "expect", "warn", "deny", "doc", "inline", "must_use", "cfg",
];

/// Traits whose impls on the owner's type do not block a method-call copy:
/// their methods either have `&self` receivers or cannot be called with the
/// literal arguments a copy needs. `Iterator` is left out on purpose.
const HARMLESS_TRAITS: [&str; 15] = [
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "Display",
    "Drop",
    "Eq",
    "From",
    "FromStr",
    "Hash",
    "Into",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "TryFrom",
];

/// The primitive integer types.
const INTEGER_TYPES: [&str; 12] = [
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
];

/// The standard derives, which emit only trait impls.
const STANDARD_DERIVES: [&str; 9] = [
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

/// Standard macros a test module may call without blocking the copy; none
/// can emit an item.
pub(super) const STANDARD_MACROS: [&str; 20] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "dbg",
    "eprint",
    "eprintln",
    "format",
    "matches",
    "panic",
    "print",
    "println",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

/// Literals for the open parameters, and the test they came from.
#[derive(Debug, PartialEq)]
pub(super) struct ReusedInputs {
    /// `(binding, literal)` for each open parameter, in parameter order.
    pub(super) values: Vec<(String, String)>,
    /// The existing test whose call supplied them.
    pub(super) test: String,
}

/// Where the owner lives, for a scope that may be another file.
pub(super) struct OwnerSite<'a> {
    /// The owner's file.
    pub(super) source: &'a str,
    /// The changed comparison's byte offset in `source`.
    pub(super) seam_offset: usize,
    /// The name an existing `tests/` file reaches the owner's crate by,
    /// when the scope is that file and not an inline module of `source`.
    pub(super) integration_crate: Option<&'a str>,
}

/// What an existing call must name to count as a call of the owner.
struct Target<'a> {
    name: &'a str,
    /// The impl type's bare name; `None` for a free function.
    type_name: Option<&'a str>,
    receiver: Option<OwnerReceiver>,
    /// Whether the bare `name(..)` names a free owner in this scope.
    bare: bool,
    /// The crate name through which `crate_name::name(..)` names a free
    /// owner from a `tests/` file.
    crate_name: Option<&'a str>,
}

/// How a `tests/` file names a crate-root owner (#17454).
struct IntegrationReach {
    /// The file imports the owner by name, or by the crate's glob.
    bare: bool,
    /// `crate_name::name(..)` reaches the owner.
    qualified: bool,
}

/// The ways `test`, a `tests/` file, provably names the crate-root free
/// function `name` of the crate it knows as `crate_name`; `None` when
/// something in the file could bind either name to anything else:
///
/// - an inner attribute other than a lint level or doc (`#![cfg(..)]` may
///   leave the whole file uncompiled), an `extern crate`, or a macro
///   definition;
/// - a declaration, binding or rename of the owner's or the crate's name;
/// - a glob import of anything but the crate, or an import of either name
///   from anywhere else.
///
/// The bare call needs `use crate_name::name;` or `use crate_name::*;` as
/// a plain unattributed item of the file. A glob of the crate anywhere in
/// the file (outside a written stub) refuses both forms when the owner's
/// file holds a macro or re-exports anything (a `use` with a visibility),
/// since the glob would also import an exported macro named like a
/// standard one.
fn integration_reach(
    test: &SourceFile,
    owner: &SourceFile,
    crate_name: &str,
    name: &str,
) -> Option<IntegrationReach> {
    const INNER_ATTRIBUTES: [&str; 5] = ["allow", "expect", "warn", "deny", "doc"];
    let plain_file = test.attrs().all(|attr| {
        attr.meta()
            .and_then(|meta| meta.simple_name())
            .is_some_and(|attr_name| INNER_ATTRIBUTES.contains(&attr_name.as_str()))
    });
    let is = |text: &str, wanted: &str| unraw(text) == unraw(wanted);
    let rebound = test.syntax().descendants().any(|node| {
        matches!(
            node.kind(),
            SyntaxKind::EXTERN_CRATE | SyntaxKind::MACRO_RULES | SyntaxKind::MACRO_DEF
        ) || ast::Name::cast(node).is_some_and(|bound| {
            // A local inside a written ripr stub (a parameter may be named
            // like the owner) cannot reach another test's call.
            let stub_local = bound
                .syntax()
                .parent()
                .is_some_and(|parent| ast::IdentPat::can_cast(parent.kind()))
                && in_ripr_stub(bound.syntax());
            !stub_local && (is(bound.text(), name) || is(bound.text(), crate_name))
        })
    });
    if !plain_file || rebound {
        return None;
    }
    let mut named = false;
    let mut glob = false;
    let mut glob_anywhere = false;
    for leaf in test
        .syntax()
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|tree| tree.use_tree_list().is_none())
        // A written stub's own `use crate_name::*;` reaches only its body.
        .filter(|tree| !in_ripr_stub(tree.syntax()))
    {
        let top_level = !leaf.syntax().ancestors().any(|ancestor| {
            ast::Module::can_cast(ancestor.kind())
                || ast::Fn::can_cast(ancestor.kind())
                || ast::BlockExpr::can_cast(ancestor.kind())
        }) && leaf
            .syntax()
            .ancestors()
            .find_map(ast::Use::cast)
            .is_some_and(|item| item.attrs().next().is_none());
        let path = super::receiver::full_use_path(&leaf);
        if leaf.star_token().is_some() {
            // The crate's own glob inside a function body (a written stub
            // has one) binds nothing else, but reaches only that body.
            if path != crate_name {
                return None;
            }
            glob_anywhere = true;
            glob |= top_level;
            continue;
        }
        // `use other::name::{self};` binds `name` through the group's own
        // path, which the `self` leaf does not spell.
        if let Some(group) = path.strip_suffix("::self") {
            let bound = group.rsplit("::").next().unwrap_or(group);
            if is(bound, name) || (is(bound, crate_name) && group != crate_name) {
                return None;
            }
            continue;
        }
        let Some(last) = leaf
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
        else {
            continue;
        };
        if leaf.rename().is_some() {
            // The new name was checked above; the old one is not bound.
            continue;
        }
        if is(last.text(), name) {
            if path != format!("{crate_name}::{name}") {
                return None;
            }
            named |= top_level;
        } else if is(last.text(), crate_name) && path != crate_name {
            return None;
        }
    }
    let owner_text = owner.syntax().text().to_string();
    let exports = owner_text.contains("macro")
        || owner
            .syntax()
            .descendants()
            .filter_map(ast::Use::cast)
            .any(|item| item.visibility().is_some());
    // The glob would also import a crate-root item named like the crate,
    // which `crate_name::name(..)` would then go through.
    let crate_namesake = owner
        .syntax()
        .descendants()
        .filter_map(ast::Name::cast)
        .any(|declared| is(declared.text(), crate_name));
    // With the glob in reach, an exported macro may stand in for
    // `assert_eq!` around either form of the call.
    if glob_anywhere && exports {
        return None;
    }
    Some(IntegrationReach {
        bare: named || glob,
        qualified: !(glob_anywhere && crate_namesake),
    })
}

/// Whether `node` sits inside a test function ripr wrote.
fn in_ripr_stub(node: &SyntaxNode) -> bool {
    node.ancestors()
        .find_map(ast::Fn::cast)
        .is_some_and(|function| is_ripr_stub(&function))
}

/// An existing call of the owner's name: its literal arguments, and the
/// expression it runs on when it is written `receiver.name(..)`, whose type
/// still has to be established.
struct OwnerCall {
    arguments: Vec<String>,
    method_receiver: Option<ast::Expr>,
}

/// Literals from an existing test's call for each binding in `open`, the
/// parameters the boundary left unwritten. `bindings` names every parameter
/// in order, as the stub spells it.
pub(super) fn reused_inputs(
    signature: &OwnerSignature,
    bindings: &[String],
    open: &[String],
    written: &[(String, String)],
    site: &OwnerSite<'_>,
    scope: &StubScope<'_>,
) -> Option<ReusedInputs> {
    let seam_offset = site.seam_offset;
    if open.is_empty() || scope.range.is_empty() || bindings.len() != signature.params.len() {
        return None;
    }
    let name = signature.name.as_str();
    let type_name = match &signature.container {
        OwnerContainer::Free => None,
        OwnerContainer::Inherent { self_type } => {
            let base = self_type.split('<').next().unwrap_or(self_type).trim();
            if base.is_empty() || base.contains("::") || base.contains('&') {
                return None;
            }
            Some(base)
        }
        _ => return None,
    };
    // Only a free function is reached from a `tests/` file.
    if site.integration_crate.is_some() && type_name.is_some() {
        return None;
    }
    // The name a test module could rebind: the free function's own, or the
    // type a method or associated function is reached through.
    let anchor = type_name.unwrap_or(name);
    // An inline module names the owner through `super`; a `tests/` file is
    // judged by `integration_reach` below.
    if site.integration_crate.is_none() && scope_shadows(scope, anchor) {
        return None;
    }
    // A type name needs the module's own import of the owner: a test that
    // imports nothing may spell a prelude type of the same name.
    if type_name.is_some_and(|base| !scope_imports_owner(scope, base)) {
        return None;
    }
    let parse = parse_clean_source_file(scope.parse_unit)?;
    let owner_parse = match site.integration_crate {
        Some(_) => parse_clean_source_file(site.source)?,
        None => parse.clone(),
    };
    let owner_file = owner_parse.tree();
    let reach = match site.integration_crate {
        Some(crate_name) => Some(integration_reach(
            &parse.tree(),
            &owner_file,
            crate_name,
            name,
        )?),
        None => None,
    };
    let target = Target {
        name,
        type_name,
        receiver: signature.receiver,
        bare: reach.as_ref().is_none_or(|reach| reach.bare),
        crate_name: site
            .integration_crate
            .filter(|_| reach.as_ref().is_some_and(|reach| reach.qualified)),
    };
    let start = TextSize::try_from(scope.range.start).ok()?;
    let end = TextSize::try_from(scope.range.end).ok()?;
    let in_scope = |node: &SyntaxNode| {
        let range = node.text_range();
        range.start() >= start && range.end() <= end
    };
    let file = parse.tree();
    let owner = owner_fn(&owner_file, seam_offset, name)?;
    // A `let`, parameter, `fn`, `const` or `static` of the owner's name in
    // the module would take the call. A local inside a written ripr stub
    // cannot reach another test's call, and the stub binds `actual` itself,
    // so skipping it keeps a second `--write` from seeing a changed body.
    let rebinds = file
        .syntax()
        .descendants()
        .filter(|node| in_scope(node))
        .filter_map(ast::Name::cast)
        .filter(|bound| {
            !(bound
                .syntax()
                .parent()
                .is_some_and(|parent| ast::IdentPat::can_cast(parent.kind()))
                && bound
                    .syntax()
                    .ancestors()
                    .find_map(ast::Fn::cast)
                    .is_some_and(|function| is_ripr_stub(&function)))
        })
        .any(|bound| unraw(bound.text()) == unraw(anchor));
    let owner_impl = owner
        .syntax()
        .parent()
        .and_then(ast::AssocItemList::cast)
        .and_then(|list| list.syntax().parent())
        .and_then(ast::Impl::cast);
    if type_name.is_some() != owner_impl.is_some() {
        return None;
    }
    // A generic type may have a same-named method on another instantiation,
    // which the spelling of a call does not tell apart.
    if let Some((owner_impl, base)) = owner_impl.as_ref().zip(type_name)
        && !declared_without_type_parameters(owner_impl, base)
    {
        return None;
    }
    let constructors = owner_impl
        .as_ref()
        .zip(type_name)
        .map(|(owner_impl, base)| constructor_names(owner_impl, base))
        .unwrap_or_default();
    // Method lookup tries `T`, then `&T`, then `&mut T`. A by-value `self`
    // owner always wins. A `&self` owner loses to a by-value trait method,
    // and a `&mut self` owner also to a `&self` one, which may be a default
    // method declared in another file.
    let trait_may_capture = match signature.receiver {
        Some(OwnerReceiver::Ref) => {
            type_name.is_some()
                && (trait_declares_method(&file, name) || implements_other_trait(&file))
        }
        Some(OwnerReceiver::RefMut) => true,
        _ => false,
    };
    // With `overflowing_literals` allowed, a literal may wrap, so neither a
    // copied value nor a guard's comparison reads as written.
    let wraps = [&file, &owner_file].iter().any(|unit| {
        unit.syntax()
            .text()
            .to_string()
            .contains("overflowing_literals")
    });
    // A `mut` parameter may be reassigned before the comparison.
    let reassignable = owner.param_list().is_some_and(|params| {
        params.params().any(|param| match param.pat() {
            Some(ast::Pat::IdentPat(ident)) => ident.mut_token().is_some(),
            _ => true,
        })
    });
    // An attribute macro on the owner, its impl, or a module around it, may
    // rewrite its body, for example to add a precondition on a copied value.
    let rewritable = owner
        .attrs()
        .chain(
            owner
                .syntax()
                .ancestors()
                .filter_map(ast::Impl::cast)
                .flat_map(|item| item.attrs().collect::<Vec<_>>()),
        )
        .chain(
            owner
                .syntax()
                .ancestors()
                .filter_map(ast::Module::cast)
                .flat_map(|module| module.attrs().collect::<Vec<_>>()),
        )
        .any(|attr| {
            !attr
                .meta()
                .and_then(|meta| meta.simple_name())
                .is_some_and(|attr_name| OWNER_ATTRIBUTES.contains(&attr_name.as_str()))
        });
    if rebinds
        || wraps
        || reassignable
        || rewritable
        || !standard_macros_only(&file, &in_scope, (start, end))
    {
        return None;
    }
    // Every name the file declares or imports. A `type i64 = f64;` or a
    // `use` of a type named `u8` would change what the stub's `let amount:
    // i64` means.
    let declared: Vec<String> = file
        .syntax()
        .descendants()
        .chain(
            site.integration_crate
                .iter()
                .flat_map(|_| owner_file.syntax().descendants()),
        )
        .filter_map(|node| {
            ast::Name::cast(node.clone())
                .map(|name| unraw(name.text()).to_string())
                .or_else(|| {
                    ast::UseTree::cast(node)
                        .and_then(|tree| tree.path())
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .map(|imported| unraw(imported.text()).to_string())
                })
        })
        .collect();
    let type_shadowed = |ty: &str| {
        ty.split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
            .any(|word| !word.is_empty() && declared.iter().any(|name| name == word))
    };
    // Whether one call of the owner, found at `node`, supplies the values.
    let judge = |node: SyntaxNode, candidate: OwnerCall| {
        let OwnerCall {
            arguments,
            method_receiver,
        } = candidate;
        if arguments.len() != bindings.len() || !runs_in_test_body(&node) {
            return None;
        }
        // The module's import of the owner's type does not reach a test
        // in a nested module, where the bare name may be the prelude's.
        if (type_name.is_some() || site.integration_crate.is_some())
            && node
                .ancestors()
                .take_while(|ancestor| in_scope(ancestor))
                .any(|ancestor| ast::Module::can_cast(ancestor.kind()))
        {
            return None;
        }
        let test = proven_test_call(&node, start, end)?;
        let function = node.ancestors().find_map(ast::Fn::cast)?;
        let leaves_first = leaves_before(&function, &node);
        // An earlier operand of the assertion may hold one in its tokens.
        let exits_inside = ast::MacroCall::cast(node.clone())
            .and_then(|call| call.token_tree())
            .is_some_and(|tree| {
                tree.syntax().descendants_with_tokens().any(|inner| {
                    matches!(inner.kind(), SyntaxKind::RETURN_KW | SyntaxKind::QUESTION)
                })
            });
        if leaves_first || exits_inside {
            return None;
        }
        // `x.check(5)` counts only when `x` is provably the owner's type;
        // another type may have a method of the same name.
        if let Some(receiver) = &method_receiver
            && (trait_may_capture
                || !type_name.is_some_and(|base| {
                    receiver_has_type(receiver, &node, &function, base, &constructors)
                }))
        {
            return None;
        }
        // An import inside the test's own body may bring in a trait whose
        // by-value method takes the call there, while the stub, which
        // lacks that import, calls the owner.
        if method_receiver.is_some()
            && function
                .syntax()
                .descendants()
                .any(|inner| ast::Use::can_cast(inner.kind()))
        {
            return None;
        }
        // An ignored test never ran the call, and an attribute macro may
        // rewrite or drop the body, so only plain test attributes count.
        if !function.attrs().all(|attr| {
            attr.meta()
                .and_then(|meta| meta.simple_name())
                .is_some_and(|attr_name| PLAIN_TEST_ATTRIBUTES.contains(&attr_name.as_str()))
        }) {
            return None;
        }
        // Each copied literal must fit its parameter's declared type.
        let mut values = Vec::new();
        for ((binding, argument), param) in bindings.iter().zip(arguments).zip(&signature.params) {
            if open.contains(binding) {
                if !literal_fits(&param.ty, &argument) || type_shadowed(&param.ty) {
                    return None;
                }
                values.push((binding.clone(), argument));
            }
        }
        // The copied values must not steer the owner away from the
        // changed comparison.
        let mut inputs = written.to_vec();
        inputs.extend(values.iter().cloned());
        let copied: Vec<String> = values.iter().map(|(binding, _)| binding.clone()).collect();
        let typed: Vec<(String, String)> = bindings
            .iter()
            .zip(&signature.params)
            .map(|(binding, param)| (binding.clone(), param.ty.trim().to_string()))
            .collect();
        // A guard is evaluated with each parameter read as the primitive
        // its type names, written inputs included, so a local type of a
        // primitive's name anywhere in the file declines the copy.
        if signature
            .params
            .iter()
            .any(|param| type_shadowed(&param.ty))
            || !reaches_seam(&owner_file, &owner, seam_offset, &copied, &inputs, &typed)
        {
            return None;
        }
        Some((values, test))
    };
    let (arguments, test) = file
        .syntax()
        .descendants()
        .filter(|node| in_scope(node))
        .find_map(|node| {
            // An assertion may hold a call of the owner in each operand;
            // when the first one's values are refused below, the second is
            // tried (#17454).
            let candidates: Vec<OwnerCall> = match node.kind() {
                SyntaxKind::CALL_EXPR | SyntaxKind::METHOD_CALL_EXPR => {
                    owner_call(&ast::Expr::cast(node.clone())?, &target)
                        .into_iter()
                        .collect()
                }
                SyntaxKind::MACRO_CALL => {
                    asserted_calls(&ast::MacroCall::cast(node.clone())?, &target)
                }
                _ => Vec::new(),
            };
            candidates
                .into_iter()
                .find_map(|candidate| judge(node.clone(), candidate))
        })?;
    Some(ReusedInputs {
        values: arguments,
        test,
    })
}

/// Whether every macro the module calls is a standard one this file does not
/// replace. Any other macro (or `include!`) may emit a function of the
/// owner's name, and a file-local `macro_rules!`, a `use` or `#[macro_use]`
/// may replace `assert_eq!` with one that never type-checks its arguments.
fn standard_macros_only(
    file: &SourceFile,
    in_scope: &impl Fn(&SyntaxNode) -> bool,
    (scope_start, scope_end): (TextSize, TextSize),
) -> bool {
    let standard = |name: &str| STANDARD_MACROS.contains(&unraw(name));
    let calls_standard = file
        .syntax()
        .descendants()
        .filter(|node| in_scope(node))
        .filter_map(ast::MacroCall::cast)
        .all(|call| {
            call.path().is_some_and(|path| {
                path.qualifier().is_none()
                    && path
                        .segment()
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|called| standard(called.text()))
            })
        });
    // An import or rename may also replace a standard derive or attribute
    // such as `#[test]`.
    let replaced = standard_names_replaced(
        file,
        &|name| STANDARD_MACROS.contains(&name),
        &|name| {
            STANDARD_DERIVES.contains(&name)
                || PLAIN_TEST_ATTRIBUTES.contains(&name)
                || MODULE_ATTRIBUTES.contains(&name)
        },
        true,
    );
    // The test module's own outer attributes sit outside its body, so read
    // them from the innermost module whose body holds the whole scope.
    let module_attributes = file
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter(|module| {
            module.item_list().is_some_and(|items| {
                let range = items.syntax().text_range();
                range.start() < scope_start && scope_end <= range.end()
            })
        })
        .max_by_key(|module| module.syntax().text_range().start())
        .into_iter()
        .flat_map(|module| module.attrs().collect::<Vec<_>>());
    let plain_attributes = file
        .syntax()
        .descendants()
        .filter(|node| in_scope(node))
        .filter_map(ast::Attr::cast)
        .chain(module_attributes)
        .all(|attr| {
            let Some(meta) = attr.meta() else {
                return false;
            };
            let Some(attr_name) = meta.simple_name() else {
                return false;
            };
            if attr_name == "derive" {
                // Every derived name after `derive` itself.
                return meta
                    .syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .filter(|token| token.kind() == SyntaxKind::IDENT)
                    .skip(1)
                    .all(|token| STANDARD_DERIVES.contains(&token.text()));
            }
            PLAIN_TEST_ATTRIBUTES.contains(&attr_name.as_str())
                || MODULE_ATTRIBUTES.contains(&attr_name.as_str())
        });
    calls_standard && !replaced && plain_attributes
}

/// Whether a `return` or `?` earlier in `function` may leave it before
/// `node` runs. One inside a macro's tokens is only a token, so those count
/// too.
pub(super) fn leaves_before(function: &ast::Fn, node: &SyntaxNode) -> bool {
    function.syntax().descendants_with_tokens().any(|inner| {
        matches!(
            inner.kind(),
            SyntaxKind::RETURN_EXPR
                | SyntaxKind::TRY_EXPR
                | SyntaxKind::QUESTION
                | SyntaxKind::RETURN_KW
        ) && inner.text_range().end() <= node.text_range().start()
    })
}

/// Whether the file may replace one of the `macros` or `also` names: a
/// `macro_rules!` or `macro` named like one of `macros`, a `use` or rename
/// that binds a `macros` or `also` name, or, when `macro_use` counts, any
/// `#[macro_use]`. Names are compared without `r#`.
pub(super) fn standard_names_replaced(
    file: &SourceFile,
    macros: &dyn Fn(&str) -> bool,
    also: &dyn Fn(&str) -> bool,
    macro_use: bool,
) -> bool {
    let standard = |name: &str| macros(unraw(name));
    let replaceable = |name: &str| macros(unraw(name)) || also(unraw(name));
    file.syntax().descendants().any(|node| {
        if matches!(node.kind(), SyntaxKind::MACRO_RULES | SyntaxKind::MACRO_DEF) {
            return node
                .children()
                .find_map(ast::Name::cast)
                .is_some_and(|defined| standard(defined.text()));
        }
        if let Some(rename) = ast::Rename::cast(node.clone()) {
            return rename
                .name()
                .is_some_and(|renamed| replaceable(renamed.text()));
        }
        if let Some(tree) = ast::UseTree::cast(node.clone()) {
            return tree
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|imported| replaceable(imported.text()));
        }
        macro_use
            && ast::Attr::cast(node).is_some_and(|attr| {
                attr.meta()
                    .and_then(|meta| meta.simple_name())
                    .is_some_and(|attr_name| attr_name == "macro_use")
            })
    })
}

/// The literal arguments of a call of the owner: `name(..)` for a free
/// function; `Type::name(..)` for an associated function or, with the
/// receiver first, a method; `receiver.name(..)` for a method.
fn owner_call(expr: &ast::Expr, target: &Target<'_>) -> Option<OwnerCall> {
    let named = |name: ast::NameRef| unraw(name.text()) == unraw(target.name);
    let (arguments, method_receiver): (Vec<ast::Expr>, _) = match expr {
        ast::Expr::CallExpr(call) => {
            let ast::Expr::PathExpr(callee) = call.expr()? else {
                return None;
            };
            let path = callee.path()?;
            let segment = path.segment()?;
            if segment.generic_arg_list().is_some() || !named(segment.name_ref()?) {
                return None;
            }
            match (target.type_name, path.qualifier()) {
                // A leading `::` names the crate root in the 2015 edition,
                // which need not be the owner's module (#21677).
                (None, None) if target.bare && segment.coloncolon_token().is_none() => {}
                (None, Some(qualifier))
                    if target
                        .crate_name
                        .is_some_and(|crate_name| is_bare_path(&qualifier, crate_name)) => {}
                (Some(base), Some(qualifier)) if is_bare_path(&qualifier, base) => {}
                _ => return None,
            }
            let mut arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
            if target.receiver.is_some() {
                // The path fixes the type, so the receiver only has to be a
                // plain value; it is not copied.
                if arguments.is_empty() || !plain_receiver(&arguments.remove(0)) {
                    return None;
                }
            }
            (arguments, None)
        }
        ast::Expr::MethodCallExpr(call) => {
            if target.receiver.is_none()
                || call.generic_arg_list().is_some()
                || !named(call.name_ref()?)
            {
                return None;
            }
            (call.arg_list()?.args().collect(), Some(call.receiver()?))
        }
        _ => return None,
    };
    Some(OwnerCall {
        arguments: arguments
            .iter()
            .map(literal_argument)
            .collect::<Option<_>>()?,
        method_receiver,
    })
}

/// Whether `path` is the single segment `name` with no generic arguments
/// and no leading `::`, which names the crate root in the 2015 edition.
fn is_bare_path(path: &ast::Path, name: &str) -> bool {
    path.qualifier().is_none()
        && path.segment().is_some_and(|segment| {
            segment.coloncolon_token().is_none()
                && segment.generic_arg_list().is_none()
                && segment
                    .name_ref()
                    .is_some_and(|found| unraw(found.text()) == unraw(name))
        })
}

/// The receiver argument of `Type::method(receiver, ..)`: a local or a
/// call or struct literal, optionally borrowed, that cannot leave the test.
fn plain_receiver(expr: &ast::Expr) -> bool {
    let inner = match expr {
        ast::Expr::RefExpr(borrow) => borrow.expr(),
        other => Some(other.clone()),
    };
    matches!(
        inner,
        Some(ast::Expr::PathExpr(_) | ast::Expr::CallExpr(_) | ast::Expr::RecordExpr(_))
    ) && !may_leave(expr.syntax())
}

/// Whether the expression holds a `?` or `return`.
fn may_leave(node: &SyntaxNode) -> bool {
    node.descendants_with_tokens()
        .any(|inner| matches!(inner.kind(), SyntaxKind::QUESTION | SyntaxKind::RETURN_KW))
}

/// Whether the method receiver of the call at `node` is provably a `base`:
/// a `base { .. }` literal or `base::constructor(..)` call, or a local the
/// test binds exactly once, before the call, as a top-level `let` of its own
/// body that is annotated `base` or initialized with one of those.
fn receiver_has_type(
    receiver: &ast::Expr,
    node: &SyntaxNode,
    function: &ast::Fn,
    base: &str,
    constructors: &[String],
) -> bool {
    let constructs = |value: &ast::Expr| {
        if may_leave(value.syntax()) {
            return false;
        }
        match value {
            ast::Expr::RecordExpr(record) => {
                record.path().is_some_and(|path| is_bare_path(&path, base))
            }
            ast::Expr::CallExpr(call) => {
                let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                    return false;
                };
                callee.path().is_some_and(|path| {
                    path.qualifier()
                        .is_some_and(|qualifier| is_bare_path(&qualifier, base))
                        && constructors.iter().any(|name| {
                            path.segment()
                                .and_then(|segment| segment.name_ref())
                                .is_some_and(|called| unraw(called.text()) == unraw(name))
                        })
                })
            }
            _ => false,
        }
    };
    let ast::Expr::PathExpr(local) = receiver else {
        return constructs(receiver);
    };
    let Some(local) = local.path().filter(|path| path.qualifier().is_none()) else {
        return false;
    };
    let local = local.syntax().text().to_string();
    let binds = |ident: &ast::IdentPat| {
        ident
            .name()
            .is_some_and(|name| unraw(name.text()) == unraw(&local))
    };
    // A second binding of the name anywhere in the test may shadow the first.
    if function
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(binds)
        .count()
        != 1
    {
        return false;
    }
    let Some(list) = function.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    list.statements().any(|statement| {
        let ast::Stmt::LetStmt(binding) = statement else {
            return false;
        };
        let bound = matches!(
            binding.pat(),
            Some(ast::Pat::IdentPat(ident))
                if binds(&ident) && ident.ref_token().is_none() && ident.pat().is_none()
        );
        if !bound || binding.syntax().text_range().end() > node.text_range().start() {
            return false;
        }
        match binding.ty() {
            // An annotation decides the type whatever the initializer is.
            Some(ty) => {
                let ty: String = ty.syntax().text().to_string().split_whitespace().collect();
                ty == base
            }
            None => binding
                .initializer()
                .is_some_and(|value| constructs(&value)),
        }
    })
}

/// Whether the module holding `owner_impl` declares `base` as a struct,
/// enum or union, and no such declaration there has a type or const
/// parameter. A type declared elsewhere counts as unknown.
fn declared_without_type_parameters(owner_impl: &ast::Impl, base: &str) -> bool {
    let Some(container) = owner_impl.syntax().parent() else {
        return false;
    };
    let declarations: Vec<ast::Adt> = container
        .children()
        .filter_map(ast::Adt::cast)
        .filter(|item| {
            item.name()
                .is_some_and(|name| unraw(name.text()) == unraw(base))
        })
        .collect();
    !declarations.is_empty()
        && declarations.iter().all(|item| {
            item.generic_param_list().is_none_or(|list| {
                list.generic_params()
                    .all(|param| matches!(param, ast::GenericParam::LifetimeParam(_)))
            })
        })
}

/// Whether the file implements any trait outside `HARMLESS_TRAITS`. Which
/// type an impl is for is not read: an alias, a `use .. as` rename or a
/// blanket impl can each make it the owner's type.
fn implements_other_trait(file: &SourceFile) -> bool {
    // The names a bare trait name may resolve to other than the standard
    // trait, read once for the whole file. `None` means any name may.
    let Some(local_names) = local_trait_names(file) else {
        return file
            .syntax()
            .descendants()
            .filter_map(ast::Impl::cast)
            .any(|item| item.trait_().is_some());
    };
    file.syntax()
        .descendants()
        .filter_map(ast::Impl::cast)
        .any(|item| {
            let Some(trait_type) = item.trait_() else {
                return false;
            };
            // Only the bare or `std`/`core`-qualified name counts: another path
            // (`levy::Display`) or a name the file declares or imports from
            // outside `std`/`core` may be another trait.
            let harmless = match trait_type {
                ast::Type::PathType(path) => path.path().is_some_and(|path| {
                    (path.qualifier().is_none() || standard_path(&path))
                        && path
                            .segment()
                            .and_then(|segment| segment.name_ref())
                            .is_some_and(|name| {
                                let name = unraw(name.text()).to_string();
                                HARMLESS_TRAITS.contains(&name.as_str())
                                    && !local_names.iter().any(|local| unraw(local) == name)
                            })
                }),
                _ => false,
            };
            !harmless
        })
}

/// Whether a path is spelled from `std` or `core`.
fn standard_path(path: &ast::Path) -> bool {
    let spelled: String = path
        .syntax()
        .text()
        .to_string()
        .split_whitespace()
        .collect();
    ["std::", "core::", "::std::", "::core::"]
        .iter()
        .any(|prefix| spelled.starts_with(prefix))
}

/// Every name the file declares as a trait or brings in with a `use`
/// outside `std`/`core`, so a bare trait of that name may not be the
/// standard one. `None` when any name may be another trait: the file has a
/// glob import from elsewhere (at any depth of a `use` group), or binds the
/// name `std` or `core` itself (a module, a rename, an `extern crate`), or
/// names `std` or `core` anywhere in a `use` from elsewhere, which is wider
/// than the imports that bind it and declines safely.
fn local_trait_names(file: &SourceFile) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for node in file.syntax().descendants() {
        let rebinds_standard_root = ast::Rename::cast(node.clone())
            .and_then(|rename| rename.name())
            .or_else(|| ast::Module::cast(node.clone()).and_then(|module| module.name()))
            .is_some_and(|name| matches!(unraw(name.text()), "std" | "core"));
        if rebinds_standard_root {
            return None;
        }
        if let Some(item) = ast::Trait::cast(node.clone()) {
            if let Some(declared) = item.name() {
                names.push(declared.text().to_string());
            }
            continue;
        }
        let Some(tree) = ast::Use::cast(node.clone()).and_then(|item| item.use_tree()) else {
            continue;
        };
        let spelled: String = tree
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        let standard = ["std::", "core::", "::std::", "::core::"]
            .iter()
            .any(|prefix| spelled.starts_with(prefix));
        if standard {
            // `use std::iter::Iterator as Display;` gives another standard
            // trait this name.
            names.extend(
                tree.syntax()
                    .descendants()
                    .filter_map(ast::Rename::cast)
                    .filter_map(|rename| rename.name())
                    .map(|name| name.text().to_string()),
            );
            continue;
        }
        // `super::*` in an inline module brings in this file's own names,
        // which the checks here read; at the top of the file it brings in
        // another file's. A glob nested in a group (`use a::{self, *};`)
        // is a glob too.
        let inline = node
            .ancestors()
            .any(|ancestor| ast::Module::can_cast(ancestor.kind()));
        let local_glob = inline && (spelled == "super::*" || spelled == "self::*");
        let glob = tree
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| token.kind() == SyntaxKind::STAR);
        if glob && !local_glob {
            return None;
        }
        names.extend(
            tree.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| token.kind() == SyntaxKind::IDENT)
                .map(|token| token.text().to_string()),
        );
    }
    // `use crate::levy::core;` binds the name without a rename.
    if names
        .iter()
        .any(|name| matches!(unraw(name), "std" | "core"))
    {
        return None;
    }
    Some(names)
}

/// Whether a trait declared or implemented in the file has a function of
/// this name.
fn trait_declares_method(file: &SourceFile, name: &str) -> bool {
    file.syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .name()
                .is_some_and(|found| unraw(found.text()) == unraw(name))
        })
        .any(|function| {
            function
                .syntax()
                .parent()
                .and_then(ast::AssocItemList::cast)
                .and_then(|list| list.syntax().parent())
                .is_some_and(|parent| {
                    ast::Trait::can_cast(parent.kind())
                        || ast::Impl::cast(parent).is_some_and(|item| item.trait_().is_some())
                })
        })
}

/// The calls of the owner written directly as asserted operands of
/// `assert!`, `assert_eq!` or `assert_ne!`, in operand order.
fn asserted_calls(call: &ast::MacroCall, target: &Target<'_>) -> Vec<OwnerCall> {
    asserted_operands(call)
        .unwrap_or_default()
        .iter()
        .filter_map(|argument| owner_call(argument, target))
        .collect()
}

/// The asserted operands of `assert!`, `assert_eq!` or `assert_ne!`.
fn asserted_operands(call: &ast::MacroCall) -> Option<Vec<ast::Expr>> {
    let path = call.path()?;
    let macro_name = path.segment()?.name_ref()?.text().to_string();
    if path.qualifier().is_some() || !ASSERTIONS.contains(&macro_name.as_str()) {
        return None;
    }
    let tree = call.token_tree()?;
    let text = tree.syntax().text().to_string();
    let inner = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .or_else(|| {
            text.strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
        })
        .or_else(|| {
            text.strip_prefix('{')
                .and_then(|rest| rest.strip_suffix('}'))
        })?;
    // The arguments, read as one tuple expression.
    let parsed = parse_clean_source_file(&format!("fn ripr_arguments() {{ let _ = ({inner}); }}"))?;
    let tuple = parsed
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::LetStmt::cast)?
        .initializer()?;
    let arguments: Vec<ast::Expr> = match tuple {
        ast::Expr::TupleExpr(tuple) => tuple.fields().collect(),
        ast::Expr::ParenExpr(paren) => vec![paren.expr()?],
        _ => return None,
    };
    // Only the asserted operands always run; the message arguments are
    // formatted only when the assertion fails.
    let operands = if macro_name == "assert" { 1 } else { 2 };
    Some(arguments.into_iter().take(operands).collect())
}

/// The innermost function around the seam, when it is the owner.
fn owner_fn(file: &SourceFile, seam_offset: usize, name: &str) -> Option<ast::Fn> {
    let offset = TextSize::try_from(seam_offset).ok()?;
    let owner = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.syntax().text_range().contains(offset))
        .max_by_key(|function| function.syntax().text_range().start())?;
    (unraw(owner.name()?.text()) == unraw(name)).then_some(owner)
}

/// Whether `node` is authored at the top level of its test's own body: a
/// statement there, the initializer of one of its `let`s, or (for a macro) a
/// statement macro there. A call under `if`, `&&`, a loop or a nested block
/// may never run.
fn runs_in_test_body(node: &SyntaxNode) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    let statement = match parent.kind() {
        SyntaxKind::EXPR_STMT | SyntaxKind::LET_STMT => parent,
        SyntaxKind::STMT_LIST => node.clone(),
        SyntaxKind::MACRO_STMTS | SyntaxKind::MACRO_EXPR => {
            let Some(grand) = parent.parent() else {
                return false;
            };
            if matches!(grand.kind(), SyntaxKind::EXPR_STMT | SyntaxKind::LET_STMT) {
                grand
            } else if grand.kind() == SyntaxKind::STMT_LIST {
                parent
            } else {
                return false;
            }
        }
        _ => return false,
    };
    if let Some(statement_let) = ast::LetStmt::cast(statement.clone())
        && statement_let.initializer().is_none_or(|init| {
            init.syntax().text_range() != node.text_range()
                && init
                    .syntax()
                    .first_child()
                    .is_none_or(|child| child.text_range() != node.text_range())
        })
    {
        return false;
    }
    statement
        .parent()
        .and_then(ast::StmtList::cast)
        .and_then(|list| list.syntax().parent())
        .and_then(ast::BlockExpr::cast)
        .and_then(|block| block.syntax().parent())
        .is_some_and(|parent| ast::Fn::can_cast(parent.kind()))
}

/// Whether a copied literal fits its parameter's declared type as written:
/// an integer literal for an integer type (a suffix must name that type, a
/// `-` needs a signed one), a number for `f32`/`f64`, `true`/`false` for
/// `bool`, a char literal for `char`, a string literal for `&str` and a byte
/// string for `&[u8]`. Any other type (an alias, `impl Trait`, `&mut`) does
/// not take a copied value.
pub(super) fn literal_fits(ty_text: &str, literal: &str) -> bool {
    let ty: String = ty_text.split_whitespace().collect();
    // `&str`, `&'_ str` or `&'a str` (and likewise `&[u8]`), never `&mut`.
    let reference = |inner: &str| {
        let Some(rest) = ty_text.trim().strip_prefix('&') else {
            return false;
        };
        let rest = rest.trim_start();
        let rest = match rest.strip_prefix('\'') {
            Some(lifetime) => lifetime
                .trim_start_matches(|c: char| crate::analysis::is_name_letter(c) || c == '_'),
            None => rest,
        };
        rest.split_whitespace().collect::<String>() == inner
    };
    let (negative, body) = match literal.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, literal),
    };
    let numeric = body.starts_with(|c: char| c.is_ascii_digit());
    if INTEGER_TYPES.contains(&ty.as_str()) {
        if !numeric || (negative && ty.starts_with('u')) {
            return false;
        }
        // `usize` and `isize` contain an `e`; look for an exponent only
        // before the suffix.
        let digits = INTEGER_TYPES
            .iter()
            .find_map(|suffix| body.strip_suffix(*suffix))
            .unwrap_or(body);
        let float_like = !body.starts_with("0x")
            && (digits.contains('.')
                || digits.contains(['e', 'E'])
                || body.ends_with("f32")
                || body.ends_with("f64"));
        let suffix = INTEGER_TYPES.iter().find(|suffix| body.ends_with(*suffix));
        // In range for the type, so `overflowing_literals` (deny by
        // default) cannot reject the stub's `let`. `isize`/`usize` use the
        // 32-bit range, which holds on every target.
        let (low, high): (i128, i128) = match ty.as_str() {
            "i8" => (i8::MIN.into(), i8::MAX.into()),
            "i16" => (i16::MIN.into(), i16::MAX.into()),
            "i32" | "isize" => (i32::MIN.into(), i32::MAX.into()),
            "i64" => (i64::MIN.into(), i64::MAX.into()),
            "i128" => (i128::MIN, i128::MAX),
            "u8" => (0, u8::MAX.into()),
            "u16" => (0, u16::MAX.into()),
            "u32" | "usize" => (0, u32::MAX.into()),
            "u64" => (0, u64::MAX.into()),
            _ => (0, i128::MAX),
        };
        let in_range = parse_integer(literal).is_some_and(|value| low <= value && value <= high);
        return !float_like && in_range && suffix.is_none_or(|suffix| *suffix == ty);
    }
    if ty == "f32" || ty == "f64" {
        let other = if ty == "f32" { "f64" } else { "f32" };
        let float_like =
            body.contains('.') || body.contains(['e', 'E']) || body.ends_with(ty.as_str());
        // Finite at the declared precision, or `overflowing_literals`
        // rejects the stub's `let`.
        let value = body
            .strip_suffix(ty.as_str())
            .unwrap_or(body)
            .replace('_', "");
        let finite = if ty == "f32" {
            value.parse::<f32>().is_ok_and(f32::is_finite)
        } else {
            value.parse::<f64>().is_ok_and(f64::is_finite)
        };
        return numeric
            && float_like
            && finite
            && !body.starts_with("0x")
            && !body.starts_with("0b")
            && !body.starts_with("0o")
            && !body.ends_with(other)
            && !INTEGER_TYPES.iter().any(|suffix| body.ends_with(suffix));
    }
    if negative {
        return false;
    }
    match ty.as_str() {
        "bool" => literal == "true" || literal == "false",
        "char" => literal.starts_with('\''),
        _ if reference("str") => {
            literal.starts_with('"') || literal.starts_with("r\"") || literal.starts_with("r#")
        }
        _ if reference("[u8]") => literal.starts_with("b\"") || literal.starts_with("br"),
        _ => false,
    }
}

/// Whether the copied values leave the owner on its way to the statement
/// holding the changed comparison, reading none of them on the way into it
/// (a guard naming only written inputs is not checked). Every
/// earlier statement of the owner's body that names a copied parameter (as
/// an identifier, or as `{name` inside a string a format macro may capture)
/// must be an `if` without `else` whose condition evaluates to false; no
/// earlier statement may bind the name of any written or copied input. The
/// comparison's own statement may name a copied value only after the
/// comparison ends, and is not an assignment or a `let`, whose value side
/// runs first.
fn reaches_seam(
    file: &SourceFile,
    owner: &ast::Fn,
    seam_offset: usize,
    copied: &[String],
    inputs: &[(String, String)],
    typed: &[(String, String)],
) -> bool {
    let Ok(offset) = TextSize::try_from(seam_offset) else {
        return false;
    };
    let Some(list) = owner.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    let names_copied = |node: &SyntaxNode, within: Option<(TextSize, TextSize)>| {
        node.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| {
                within.is_none_or(|(start, end)| {
                    token.text_range().start() >= start && token.text_range().end() <= end
                })
            })
            .any(|token| {
                copied.iter().any(|name| match token.kind() {
                    SyntaxKind::IDENT => unraw(name) == unraw(token.text()),
                    // `{name}` and the width or precision capture `{:name$}`.
                    // Read the decoded text, since an escape such as `\x7b`
                    // spells `{`; a string that does not decode counts.
                    SyntaxKind::STRING => ast::String::cast(token.clone())
                        .and_then(|string| string.value().ok().map(|text| text.into_owned()))
                        .is_none_or(|text| {
                            text.contains(&format!("{{{}", unraw(name)))
                                || text.contains(&format!("{}$", unraw(name)))
                        }),
                    _ => false,
                })
            })
    };
    let is_input = |text: &str| inputs.iter().any(|(name, _)| unraw(name) == unraw(text));
    // A pattern binding an input's name. A macro handed that name may also
    // expand to a `let` of it, which `foreign_macro` refuses.
    let binds_input = |node: &SyntaxNode| {
        node.descendants()
            .filter_map(ast::IdentPat::cast)
            .filter_map(|ident| ident.name())
            .any(|bound| is_input(bound.text()))
    };
    // `include!`, a procedural macro or any macro other than a standard one
    // may read a copied value without spelling its name; so may a macro
    // nested inside a standard one's arguments.
    let foreign_macro = |node: &SyntaxNode| {
        node.descendants()
            .filter_map(ast::MacroCall::cast)
            .any(|call| {
                let standard = call
                    .path()
                    .filter(|path| path.qualifier().is_none())
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|called| STANDARD_MACROS.contains(&unraw(called.text())));
                !standard
                    || call.token_tree().is_some_and(|tree| {
                        tree.syntax()
                            .descendants_with_tokens()
                            .any(|inner| inner.kind() == SyntaxKind::BANG)
                    })
            })
    };
    let nodes = list
        .statements()
        .map(|statement| statement.syntax().clone())
        .chain(list.tail_expr().map(|tail| tail.syntax().clone()));
    for node in nodes {
        if node.text_range().contains(offset) {
            // The innermost comparison at the seam bounds the region where
            // the copied values may appear: only after it.
            let Some(comparison) = node
                .descendants()
                .filter_map(ast::BinExpr::cast)
                .filter(|bin| {
                    bin.syntax().text_range().contains(offset)
                        && matches!(bin.op_kind(), Some(ast::BinaryOp::CmpOp(_)))
                })
                .max_by_key(|bin| bin.syntax().text_range().start())
            else {
                return false;
            };
            // A comparison in a closure or `async` block runs only if and
            // when something later calls it, which a copied value may decide.
            let deferred = comparison
                .syntax()
                .ancestors()
                .take_while(|ancestor| ancestor != &node)
                .any(|ancestor| {
                    ast::ClosureExpr::can_cast(ancestor.kind())
                        || ast::BlockExpr::cast(ancestor)
                            .is_some_and(|block| block.async_token().is_some())
                });
            if deferred {
                return false;
            }
            // An assignment runs its right side before its place, so a
            // comparison anywhere inside one may follow a copied value.
            let assignment = comparison
                .syntax()
                .ancestors()
                .take_while(|ancestor| ancestor != &node)
                // The statement itself, when it is a tail assignment.
                .chain(std::iter::once(node.clone()))
                .chain(
                    ast::ExprStmt::cast(node.clone())
                        .and_then(|stmt| stmt.expr())
                        .map(|expr| expr.syntax().clone()),
                )
                .filter_map(ast::BinExpr::cast)
                .any(|bin| matches!(bin.op_kind(), Some(ast::BinaryOp::Assignment { .. })));
            let start = node.text_range().start();
            let end = comparison.syntax().text_range().end();
            let rebinds_before = node
                .descendants()
                .filter(|inner| {
                    inner.text_range().end() <= comparison.syntax().text_range().start()
                })
                .any(|inner| {
                    (ast::IdentPat::can_cast(inner.kind()) && binds_input(&inner))
                        || (ast::MacroCall::can_cast(inner.kind()) && foreign_macro(&inner))
                });
            return !assignment
                && !rebinds_before
                && !ast::LetStmt::can_cast(node.kind())
                && !names_copied(&node, Some((start, end)));
        }
        if binds_input(&node) || foreign_macro(&node) {
            return false;
        }
        if !names_copied(&node, None) {
            continue;
        }
        let Some(ast::Expr::IfExpr(guard)) = ast::ExprStmt::cast(node).and_then(|stmt| stmt.expr())
        else {
            return false;
        };
        if guard.else_branch().is_some() || guard.attrs().next().is_some() {
            return false;
        }
        let Some(condition) = guard.condition() else {
            return false;
        };
        // The evaluator compares integers untyped, so every integer literal
        // in the guard must fit each integer type in play (a parameter it
        // names or a literal's suffix), or a lint allowance elsewhere may let
        // the literal wrap.
        let named: Vec<&str> = condition
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::IDENT)
            .filter_map(|token| {
                typed
                    .iter()
                    .find(|(name, _)| unraw(name) == unraw(token.text()))
                    .map(|(_, ty)| ty.as_str())
            })
            .filter(|ty| INTEGER_TYPES.contains(ty))
            .collect();
        let literals = condition
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::INT_NUMBER)
            .collect::<Vec<_>>();
        // A suffixed literal types its comparison too. An unsuffixed one
        // may sit in a comparison with no typed operand, where it is an
        // `i32`, so it must fit `i32` as well.
        let mut in_play: Vec<&str> = named;
        in_play.extend(literals.iter().filter_map(|literal| {
            INTEGER_TYPES
                .iter()
                .find(|suffix| literal.text().ends_with(*suffix))
                .copied()
        }));
        let unsuffixed = literals.iter().any(|literal| {
            !INTEGER_TYPES
                .iter()
                .any(|suffix| literal.text().ends_with(*suffix))
        });
        if in_play.is_empty() || unsuffixed {
            in_play.push("i32");
        }
        let literals_fit = literals.iter().all(|literal| {
            let text = literal.text();
            let digits = INTEGER_TYPES
                .iter()
                .find_map(|suffix| text.strip_suffix(*suffix))
                .unwrap_or(text);
            in_play.iter().all(|ty| literal_fits(ty, digits))
        });
        if !literals_fit || condition_value(file, &condition, inputs) != Some(false) {
            return false;
        }
    }
    false
}
