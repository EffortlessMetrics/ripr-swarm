//! A trait impl method called on a receiver the index types.
//!
//! `impl BufMut for BytesMut { fn advance_mut }` shares its method name with
//! the trait declaration and every other impl, so a call only relates to it
//! once the receiver is known to be a `BytesMut`. The text receiver rule
//! knows three constructor names (`new`, `default`, `from`), so
//! `BytesMut::with_capacity(8).advance_mut(1)` and a binding built by any
//! other associated function stayed a name-only match. An inherent method of
//! the same type already resolves those receivers through the indexed
//! declaration of the constructor.
//!
//! This module lends that receiver authority to a trait impl method, and adds
//! the checks a trait method needs that an inherent one does not: with a
//! receiver of the impl's type, method-call syntax still runs something else
//! when the type has another method of that name, or when an impl the index
//! does not list could define one, or when a standard library trait has a
//! method of that name. Each of those keeps the name-only relation. A receiver
//! typed by one indexed factory method's declared return (the bytes
//! `buf.writer()` shape) uses the same refusals, plus the factory method's own
//! rival/ambiguity controls. Nothing here refuses a relation another rule grants.

use super::{
    FunctionContainer, FunctionSummary, MethodReturnReceiverProof, RustIndex, TestSummary,
    compact_impl_type_name, impl_trait_name_from_path,
    inherent_receiver_call_resolution_with_method_returns,
};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasGenericArgs, HasGenericParams, HasName, HasTypeBounds},
};

/// Whether `test` calls `owner`, a trait impl method taking `self`, on a
/// receiver the index types as the impl's self type, where that type has no
/// other method of the name that could take the call. `false` whenever any
/// part of that is not established.
pub(super) fn typed_receiver_runs_trait_impl(
    test: &TestSummary,
    owner: &FunctionSummary,
    impl_type: &str,
    index: &RustIndex,
    trust_unplaced_standard_root: bool,
) -> bool {
    let FunctionContainer::TraitImpl {
        trait_path,
        self_ty,
        ..
    } = &owner.item.container
    else {
        return false;
    };
    if !owner.item.has_self_param
        || !self_type_is_a_named_type(self_ty)
        || compact_impl_type_name(self_ty).as_deref() != Some(impl_type)
    {
        return false;
    }
    // The receiver is typed by the type's name alone, so the name must
    // declare one type. A primitive (`impl Shout for str`, #17944) is declared
    // by no workspace item, and one that is would be that item instead.
    let declared = super::super::owner_pin::workspace_type_name_count(impl_type, index);
    if declared != usize::from(!super::is_primitive_type_qualifier(impl_type)) {
        return false;
    }
    let owner_trait = impl_trait_name_from_path(trait_path);
    // A generic trait (`Measure<u8>`) can be implemented for the type again
    // under other arguments, each with or without the method, and the call's
    // argument types select among them; the name-typed receiver reads none
    // of that. A defaulted parameter (`trait Measure<T = u8>`) lets the
    // owner's impl name the trait with no arguments, so the declaration is
    // read too.
    if (super::is_primitive_type_qualifier(impl_type)
        && a_primitive_inherent_method_names_the_method(owner.name.as_str()))
        || generic_arguments(trait_path).is_some()
        || super::super::implicit_call::workspace_trait_is_generic(owner_trait, index)
    {
        return false;
    }
    let resolution = inherent_receiver_call_resolution_with_method_returns(
        test,
        owner.name.as_str(),
        impl_type,
        Some(index),
        Some(owner),
        trust_unplaced_standard_root,
    );
    // A method-return proof carries more than the outer type name: the
    // factory's declared `Writer<Self>` substitution also names the concrete
    // generic argument. When that argument is proved to satisfy the owner
    // impl's bounds, the impl covers this receiver even though the type name
    // alone could be another specialization.
    let method_return_covers_impl = resolution
        .method_return
        .as_ref()
        .is_some_and(|proof| method_return_receiver_covers_impl(owner, self_ty, proof, index));
    // Once the factory return names concrete generic arguments, the impl has
    // to cover that specialization. A bounded generic impl does not exist for
    // a concrete argument that fails its bounds, even when the trait method
    // itself has no default a sibling specialization could inherit.
    if resolution.method_return.is_some()
        && generic_arguments(self_ty).is_some()
        && !method_return_covers_impl
    {
        return false;
    }
    // `write_all` names only one standard trait method, `Write::write_all`.
    // An impl of that same standard trait is therefore the method resolution
    // winner for an exactly typed receiver, not a rival the name-only reading
    // has to fear. The path checks keep a same-named workspace trait or a
    // constructor-only receiver on the old refusal; a generic specialization
    // still needs the separate coverage proof below.
    if a_standard_trait_names_the_method(owner.name.as_str())
        && !(resolution.method_return.is_some()
            && owner_is_the_one_standard_trait_method(owner, owner_trait, index))
    {
        return false;
    }
    if super::super::implicit_call::unindexed_impl_may_take_method_call(owner, owner_trait, index) {
        return false;
    }
    if (a_sibling_specialization_may_inherit_the_default(owner, owner_trait, self_ty, index)
        && !method_return_covers_impl)
        || the_type_derefs(impl_type, index)
        || a_borrowed_receiver_meets_a_by_value_owner(test, owner)
        || a_variant_shaped_path_names_no_declared_variant(test, impl_type, index)
    {
        return false;
    }
    resolution.resolves && !another_method_may_take_the_call(owner, owner_trait, impl_type, index)
}

/// A self type written as a path (`Chain<T, U>`, `crate::Limit`). A
/// reference, pointer, slice, array, tuple or trait object is implemented
/// for another type than the one a constructor returns.
fn self_type_is_a_named_type(self_ty: &str) -> bool {
    let ty = self_ty.trim();
    !ty.is_empty()
        && !ty.starts_with(['&', '*', '[', '(', '<', '!'])
        && !["dyn ", "impl ", "fn(", "fn ", "unsafe ", "extern "]
            .iter()
            .any(|prefix| ty.starts_with(prefix))
}

/// #17712: every check of [`typed_receiver_runs_trait_impl`] but the receiver:
/// once a call's receiver is known to be an `impl_type`, the call runs
/// `owner`.
pub(super) fn method_call_on_type_runs_trait_impl(
    test: &TestSummary,
    owner: &FunctionSummary,
    impl_type: &str,
    index: &RustIndex,
) -> bool {
    let FunctionContainer::TraitImpl {
        trait_path,
        self_ty,
        ..
    } = &owner.item.container
    else {
        return false;
    };
    if !owner.item.has_self_param
        || !self_type_is_a_named_type(self_ty)
        || compact_impl_type_name(self_ty).as_deref() != Some(impl_type)
    {
        return false;
    }
    // The receiver is typed by the type's name alone, so the name must
    // declare one type. A primitive (`impl Shout for str`, #17944) is declared
    // by no workspace item, and one that is would be that item instead.
    let declared = super::super::owner_pin::workspace_type_name_count(impl_type, index);
    if declared != usize::from(!super::is_primitive_type_qualifier(impl_type)) {
        return false;
    }
    let owner_trait = impl_trait_name_from_path(trait_path);
    // A generic trait (`Measure<u8>`) can be implemented for the type again
    // under other arguments, each with or without the method, and the call's
    // argument types select among them; the name-typed receiver reads none
    // of that. A defaulted parameter (`trait Measure<T = u8>`) lets the
    // owner's impl name the trait with no arguments, so the declaration is
    // read too.
    if a_standard_trait_names_the_method(owner.name.as_str())
        || (super::is_primitive_type_qualifier(impl_type)
            && a_primitive_inherent_method_names_the_method(owner.name.as_str()))
        || generic_arguments(trait_path).is_some()
        || super::super::implicit_call::workspace_trait_is_generic(owner_trait, index)
    {
        return false;
    }
    if super::super::implicit_call::unindexed_impl_may_take_method_call(owner, owner_trait, index) {
        return false;
    }
    if a_sibling_specialization_may_inherit_the_default(owner, owner_trait, self_ty, index)
        || the_type_derefs(impl_type, index)
        || a_borrowed_receiver_meets_a_by_value_owner(test, owner)
        || a_variant_shaped_path_names_no_declared_variant(test, impl_type, index)
    {
        return false;
    }
    !another_method_may_take_the_call(owner, owner_trait, impl_type, index)
}

/// #17712: the types on which a method call of `owner`'s name runs `owner`, a
/// trait default: each has one plain `impl Trait for Type` in the workspace
/// that does not define the method, and nothing else of the name on it.
///
/// Empty when any part is unread for every type: a generic trait or a second
/// trait of the name, a standard trait's method name, or an impl that a macro
/// or a blanket header may add.
pub(super) fn types_keeping_the_default(
    owner: &FunctionSummary,
    trait_name: &str,
    index: &RustIndex,
) -> Vec<String> {
    let name = owner.name.strip_prefix("r#").unwrap_or(&owner.name);
    let trait_name = impl_trait_name_from_path(trait_name);
    if !owner.item.has_body
        || a_standard_trait_names_the_method(name)
        || super::super::implicit_call::workspace_trait_is_generic(trait_name, index)
        || super::super::implicit_call::workspace_renames_type(trait_name, index)
    {
        return Vec::new();
    }
    let mut declared_traits = 0usize;
    let mut kept: Vec<Option<String>> = Vec::new();
    for (path, facts) in index.files().iter() {
        if !facts.data().source.contains(trait_name) {
            continue;
        }
        let Some(tree) = index
            .source_syntax
            .get(index, path)
            .and_then(|snapshot| snapshot.tree())
        else {
            return Vec::new();
        };
        for node in tree.syntax().descendants() {
            if let Some(declaration) = ast::Trait::cast(node.clone()) {
                declared_traits += usize::from(
                    declaration
                        .name()
                        .is_some_and(|declared| declared.text() == trait_name),
                );
            }
            let Some(item) = ast::Impl::cast(node) else {
                continue;
            };
            let Some(ast::Type::PathType(implemented)) = item.trait_() else {
                continue;
            };
            let implemented = implemented.syntax().text().to_string();
            if impl_trait_name_from_path(&implemented) != trait_name {
                continue;
            }
            // `impl<T> Shape for T` may be the impl of any type.
            if item.generic_param_list().is_some() {
                return Vec::new();
            }
            let plain = item.attrs().next().is_none();
            let overrides = item.assoc_item_list().is_some_and(|items| {
                items.assoc_items().any(|item| match item {
                    ast::AssocItem::Fn(function) => function
                        .name()
                        .is_some_and(|bound| bound.text().trim_start_matches("r#") == name),
                    ast::AssocItem::MacroCall(_) => true,
                    _ => false,
                })
            });
            if !plain || overrides {
                continue;
            }
            kept.push(match item.self_ty() {
                Some(ast::Type::PathType(ty)) => ty
                    .path()
                    .filter(|path| {
                        path.segment()
                            .is_some_and(|last| last.generic_arg_list().is_none())
                    })
                    .and_then(|path| path.segment())
                    .and_then(|last| last.name_ref())
                    .map(|last| last.text().to_string()),
                _ => None,
            });
        }
    }
    if declared_traits != 1 {
        return Vec::new();
    }
    kept.into_iter()
        .flatten()
        .filter(|ty| {
            super::super::owner_pin::workspace_type_name_count(ty, index) == 1
                && !super::super::implicit_call::workspace_renames_type(ty, index)
                && !the_type_derefs(ty, index)
                && !index.functions().iter().any(|function| {
                    function.id != owner.id
                        && function.name.strip_prefix("r#").unwrap_or(&function.name) == name
                        && match &function.item.container {
                            FunctionContainer::Free | FunctionContainer::Local => false,
                            FunctionContainer::Unknown => true,
                            FunctionContainer::Inherent { self_ty }
                            | FunctionContainer::TraitImpl { self_ty, .. } => {
                                on_the_same_type(self_ty, ty, index)
                            }
                            FunctionContainer::Trait { .. } => function.item.has_body,
                        }
                })
        })
        .collect()
}

fn compact_type_text(text: &str) -> String {
    text.split_whitespace().collect()
}

/// The parsed impl block holding `owner`, verified against the owner fact's
/// trait and self type. The owner's start line lies inside its impl even when
/// attributes precede the `fn` on that line; nested impl items are not legal
/// Rust, so the containing match is unique.
fn owner_impl_block(
    owner: &FunctionSummary,
    owner_trait: &str,
    self_ty: &str,
    index: &RustIndex,
) -> Option<ast::Impl> {
    let facts = index.files().get(&owner.file)?;
    let source = &facts.data().source;
    let offset = source
        .split_inclusive('\n')
        .take(owner.start_line.checked_sub(1)?)
        .map(str::len)
        .sum::<usize>() as u32;
    let tree = index.source_syntax.get(index, &owner.file)?.tree()?;
    let wanted_self = compact_type_text(self_ty);
    tree.syntax()
        .descendants()
        .filter_map(ast::Impl::cast)
        .filter(|block| {
            let range = block.syntax().text_range();
            u32::from(range.start()) <= offset && offset <= u32::from(range.end())
        })
        .filter(|block| {
            block
                .self_ty()
                .is_some_and(|ty| compact_type_text(&ty.syntax().text().to_string()) == wanted_self)
                && block.trait_().is_some_and(|ty| {
                    impl_trait_name_from_path(&compact_type_text(&ty.syntax().text().to_string()))
                        == owner_trait
                })
        })
        .last()
}

/// Type parameters of the owner's impl with the trait bounds this bounded
/// reading can prove. Lifetimes impose no type-trait bound and are omitted.
/// `Sized`/`?Sized` need no workspace impl evidence. Any defaulted, const,
/// lifetime-bound, higher-ranked, parenthesized or generic bound makes the
/// header unreadable here and fails closed, as does a `where` clause.
fn bounded_impl_type_parameters(
    owner: &FunctionSummary,
    owner_trait: &str,
    self_ty: &str,
    index: &RustIndex,
) -> Option<Vec<(String, Vec<String>)>> {
    let block = owner_impl_block(owner, owner_trait, self_ty, index)?;
    if block.where_clause().is_some() {
        return None;
    }
    let mut read = Vec::new();
    if let Some(params) = block.generic_param_list() {
        for param in params.generic_params() {
            let ast::GenericParam::TypeParam(param) = param else {
                continue;
            };
            if param.default_type().is_some() {
                return None;
            }
            let name = param.name()?.text().to_string();
            let mut bounds = Vec::new();
            if let Some(list) = param.type_bound_list() {
                for bound in list.bounds() {
                    let text = compact_type_text(&bound.syntax().text().to_string());
                    if text == "Sized" || text == "?Sized" {
                        continue;
                    }
                    if bound.question_mark_token().is_some()
                        || bound.lifetime().is_some()
                        || bound.for_binder().is_some()
                        || bound.use_bound_generic_args().is_some()
                        || bound.async_token().is_some()
                        || bound.const_token().is_some()
                        || bound.tilde_token().is_some()
                    {
                        return None;
                    }
                    let ty = bound.ty()?;
                    let text = compact_type_text(&ty.syntax().text().to_string());
                    if text.contains(['<', '(', '[']) {
                        return None;
                    }
                    let name = text.rsplit("::").next()?.trim_start_matches("r#");
                    if name.is_empty() || !name.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
                    {
                        return None;
                    }
                    bounds.push(text);
                }
            }
            read.push((name, bounds));
        }
    }
    Some(read)
}

/// Whether indexed impl rows written with the same trait-path spelling prove
/// `ty` implements `trait_name`. A same-leaf namesake or alias is not resolved
/// here and cannot borrow the implementation.
fn trait_bound_is_proved(trait_name: &str, ty: &str, index: &RustIndex) -> bool {
    index.functions().iter().any(|function| {
        matches!(&function.item.container,
            FunctionContainer::TraitImpl { trait_path, self_ty, .. }
                if trait_path.split_whitespace().collect::<String>() == trait_name
                    && compact_impl_type_name(self_ty).as_deref() == Some(ty)
                    && (!self_ty.contains('<') || compact_type_text(self_ty) == ty)
                    && !self_ty.trim_start().starts_with('&'))
    })
}

/// Whether the exact return type of the receiver's factory proves the
/// owner's generic impl covers this receiver. Each type parameter in the
/// impl self type must be substituted consistently by the return type, and
/// every readable bound on that parameter must be proved for its concrete
/// argument. Concrete arguments must match exactly. This is deliberately
/// narrower than type inference: `impl<B: BufMut> Write for Writer<B>` plus
/// factory return `Writer<BytesMut>` qualifies because the factory receiver
/// `BytesMut` is a proved `BufMut`.
fn method_return_receiver_covers_impl(
    owner: &FunctionSummary,
    self_ty: &str,
    proof: &MethodReturnReceiverProof,
    index: &RustIndex,
) -> bool {
    let FunctionContainer::TraitImpl { trait_path, .. } = &owner.item.container else {
        return false;
    };
    let owner_trait = impl_trait_name_from_path(trait_path);
    let (Some(impl_args), Some(returned_args)) =
        (generic_arguments(self_ty), generic_arguments(proof))
    else {
        return false;
    };
    if impl_args.len() != returned_args.len() {
        return false;
    }
    let Some(parameters) = bounded_impl_type_parameters(owner, owner_trait, self_ty, index) else {
        return false;
    };
    let mut bindings: Vec<(&str, &str)> = Vec::new();
    for (formal, actual) in impl_args.iter().zip(returned_args.iter()) {
        let formal = formal.as_str();
        let actual = actual.as_str();
        if formal.starts_with('\'') {
            if formal != actual {
                return false;
            }
            continue;
        }
        if parameters.iter().any(|(parameter, _)| parameter == formal) {
            if let Some(&(_, previous)) = bindings.iter().find(|(name, _)| *name == formal) {
                if previous != actual {
                    return false;
                }
            } else {
                bindings.push((formal, actual));
            }
        } else if formal != actual {
            return false;
        }
    }
    parameters.iter().all(|(parameter, bounds)| {
        bounds.is_empty()
            || bindings
                .iter()
                .find(|(name, _)| name == parameter)
                .is_some_and(|(_, concrete)| {
                    bounds
                        .iter()
                        .all(|bound| trait_bound_is_proved(bound, concrete, index))
                })
    })
}

/// The nearest module containing a syntax node, or `None` at file root.
/// A `use` applies to an impl only in that same module scope.
fn enclosing_module(node: &ra_ap_syntax::SyntaxNode) -> Option<ra_ap_syntax::SyntaxNode> {
    node.ancestors()
        .skip(1)
        .find_map(ast::Module::cast)
        .map(|module| module.syntax().clone())
}

/// Whether a `use` in the impl's own module scope imports `wanted` exactly
/// (`std::io`) or through the `self` leaf of a braced import
/// (`use std::io::{self, Write}`).
fn impl_module_imports(block: &ast::Impl, wanted: &str) -> bool {
    let wanted = wanted.split_whitespace().collect::<String>();
    let impl_module = enclosing_module(block.syntax());
    block.syntax().ancestors().last().is_some_and(|root| {
        root.descendants().filter_map(ast::Use::cast).any(|item| {
            enclosing_module(item.syntax()) == impl_module
                && item.use_tree().is_some_and(|tree| {
                    let leaves: Vec<_> = if tree.use_tree_list().is_none() {
                        vec![tree]
                    } else {
                        tree.syntax()
                            .descendants()
                            .filter_map(ast::UseTree::cast)
                            .filter(|leaf| leaf.use_tree_list().is_none())
                            .collect()
                    };
                    leaves.iter().any(|leaf| {
                        if leaf.rename().is_some() {
                            return false;
                        }
                        let mut path = super::dispatch_target::use_tree_path(leaf).join("::");
                        if leaf.star_token().is_some() {
                            path.push_str("::*");
                        } else if path.ends_with("::self") {
                            path.truncate(path.len() - "::self".len());
                        }
                        path == wanted
                    })
                })
        })
    })
}

/// Whether the impl's written trait path is the standard library's `Write`.
/// The fully qualified form needs no import evidence; the bytes crate's
/// ordinary `io::Write` spelling is read only when the impl's own module
/// imports `std::io`, and a bare `Write` only when that module imports the
/// trait itself. Other import aliases stay unread.
fn trait_path_is_standard_write(
    trait_path: &str,
    owner: &FunctionSummary,
    owner_trait: &str,
    index: &RustIndex,
) -> bool {
    let trait_path = compact_type_text(trait_path);
    if trait_path == "std::io::Write" {
        return true;
    }
    let Some(block) = owner_impl_block(
        owner,
        owner_trait,
        match &owner.item.container {
            FunctionContainer::TraitImpl { self_ty, .. } => self_ty,
            _ => return false,
        },
        index,
    ) else {
        return false;
    };
    (trait_path == "io::Write" && impl_module_imports(&block, "std::io"))
        || (trait_path == "Write"
            && (impl_module_imports(&block, "std::io::Write")
                || impl_module_imports(&block, "std::io::*")))
}

/// Whether `owner` is the one standard trait impl that declares its method
/// name. The uniqueness half is name-only across the standard-method table;
/// the path half separately establishes that the workspace impl really is
/// that standard trait rather than a workspace trait sharing its last
/// segment. Only `Write` has a path resolver in this bounded slice.
fn owner_is_the_one_standard_trait_method(
    owner: &FunctionSummary,
    owner_trait: &str,
    index: &RustIndex,
) -> bool {
    let FunctionContainer::TraitImpl { trait_path, .. } = &owner.item.container else {
        return false;
    };
    let name = owner.name.strip_prefix("r#").unwrap_or(&owner.name);
    let mut standard_traits = STANDARD_TRAIT_METHODS
        .iter()
        .filter(|(_, methods)| methods.contains(&name));
    let (Some((standard, _)), None) = (standard_traits.next(), standard_traits.next()) else {
        return false;
    };
    *standard == owner_trait
        // A workspace trait of the same leaf may be what `std::io::Write`,
        // `io::Write` or bare `Write` resolves to here (`mod std` can shadow
        // the extern crate in an unleading path). This bounded exception has
        // no module resolver, so any workspace namesake keeps the old refusal.
        && super::same_leaf_trait_declarations(owner_trait, index).is_empty()
        && match owner_trait {
            "Write" => trait_path_is_standard_write(trait_path, owner, owner_trait, index),
            _ => false,
        }
}

/// Whether the owner's impl is for one specialization of a generic type
/// (`impl Shape for Square<u32>`) while its trait has a default the index
/// can see, or a declaration it cannot. A sibling `impl Shape for
/// Square<u8> {}` lists no method, so no indexed row names it, yet
/// `Square::with_side(3u8).area()` runs the default. The receiver is typed
/// by the type's name alone and cannot tell the two apart. An impl whose
/// every generic argument is a lifetime or one of the impl's own type
/// parameters (`impl<T, U> BufMut for Chain<T, U>`) covers the whole type,
/// so coherence leaves it the only impl of the trait for that type. That
/// reading needs the owner's own impl header: distinct parameters with no
/// bound and no `where` clause. `impl<T> Shape for Pair<T, T>` leaves
/// `Pair<u8, u16>` to another impl, and a bound narrows the same way.
fn a_sibling_specialization_may_inherit_the_default(
    owner: &FunctionSummary,
    owner_trait: &str,
    self_ty: &str,
    index: &RustIndex,
) -> bool {
    let Some(arguments) = generic_arguments(self_ty) else {
        return false;
    };
    let covers_the_whole_type = index.files().get(&owner.file).is_some_and(|facts| {
        unbounded_impl_parameters(
            &facts.data().source,
            ImplSite {
                line: owner.start_line,
                function: &owner.name,
                trait_name: owner_trait,
                self_ty,
            },
        )
        .is_some_and(|parameters| {
            let mut seen = Vec::new();
            arguments.iter().all(|argument| {
                argument.starts_with('\'')
                    || (parameters.contains(argument) && !seen.contains(argument) && {
                        seen.push(argument.clone());
                        true
                    })
            })
        })
    });
    if covers_the_whole_type {
        return false;
    }
    let name = owner.name.strip_prefix("r#").unwrap_or(&owner.name);
    let mut declarations = index.functions().iter().filter(|function| {
        function.name.strip_prefix("r#").unwrap_or(&function.name) == name
            && matches!(&function.item.container, FunctionContainer::Trait { trait_name }
                if impl_trait_name_from_path(trait_name) == owner_trait)
    });
    match declarations.next() {
        None => true,
        Some(first) => first.item.has_body || declarations.any(|other| other.item.has_body),
    }
}

/// Where an owner method sits: its 1-based start line, its name, and the
/// trait and self type of the impl that holds it.
struct ImplSite<'a> {
    line: usize,
    function: &'a str,
    trait_name: &'a str,
    self_ty: &'a str,
}

/// The type parameters of the impl block that holds the owner at `site`,
/// when its header is `impl<..> Trait for self_ty` with every type parameter
/// a bare name: no bound, default or `const`, and no `where` clause.
/// Lifetimes are left out. The header is the nearest item-level `impl`
/// before the owner's `fn`, so a later impl on the same line is never read.
/// `None` whenever the header is not read that way, including a nearest
/// `impl` for another trait or self type.
fn unbounded_impl_parameters(source: &str, site: ImplSite<'_>) -> Option<Vec<String>> {
    let masked = super::mask_comments_and_strings(source);
    let line_start = masked
        .split_inclusive('\n')
        .take(site.line.checked_sub(1)?)
        .map(str::len)
        .sum::<usize>();
    // The owner's start line may hold its attributes, so its `fn` is the
    // first one of its name from that line on.
    let from_owner = masked.get(line_start..)?;
    let function = site.function.strip_prefix("r#").unwrap_or(site.function);
    let end = line_start
        + super::super::owner_pin::whole_word_offsets(from_owner, function)
            .into_iter()
            .find(|&at| {
                from_owner[..at]
                    .trim_end()
                    .strip_suffix("fn")
                    .is_some_and(|before| {
                        !before.ends_with(|ch: char| ch.is_alphanumeric() || ch == '_')
                    })
            })?;
    // An item-level `impl` starts a statement; `-> impl Iterator` and an
    // argument's `impl Trait` do not.
    let header_at = super::super::owner_pin::whole_word_offsets(masked.get(..end)?, "impl")
        .into_iter()
        .rev()
        .find(|&offset| {
            let before = masked[..offset].trim_end();
            before.is_empty()
                || before.ends_with(['}', ';', '{', ']'])
                || before.ends_with("unsafe")
                || before.ends_with("default")
        })?;
    let after = &masked[header_at + "impl".len()..];
    let header = &after[..after.find('{')?];
    let header = header.trim_start();
    let (generics, rest) = match header.strip_prefix('<') {
        Some(inner) => {
            let mut depth = 1usize;
            let bytes = inner.as_bytes();
            let close = (0..bytes.len()).find(|&at| match bytes[at] {
                b'<' => {
                    depth += 1;
                    false
                }
                b'>' if at > 0 && bytes[at - 1] == b'-' => false,
                b'>' => {
                    depth -= 1;
                    depth == 0
                }
                _ => false,
            })?;
            (&inner[..close], &inner[close + 1..])
        }
        None => ("", header),
    };
    let (trait_part, self_part) = rest.split_once(" for ")?;
    let trait_part = trait_part.trim();
    let trait_name = trait_part
        .split('<')
        .next()
        .unwrap_or(trait_part)
        .rsplit("::")
        .next()
        .unwrap_or(trait_part)
        .trim();
    if trait_name != site.trait_name {
        return None;
    }
    let squeeze = |text: &str| text.split_whitespace().collect::<String>();
    if !super::super::owner_pin::whole_word_offsets(self_part, "where").is_empty()
        || squeeze(self_part) != squeeze(site.self_ty)
    {
        return None;
    }
    let mut parameters = Vec::new();
    for parameter in generics.split(',').map(str::trim) {
        if parameter.is_empty() || parameter.starts_with('\'') {
            continue;
        }
        if !parameter
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '_')
        {
            return None;
        }
        parameters.push(parameter.to_string());
    }
    Some(parameters)
}

/// Whether the test writes `impl_type::Name` with a capitalised `Name` that
/// no `enum impl_type` in the workspace declares as a variant. Such a path
/// is read as a variant constructor by the receiver rule, yet it may be an
/// associated function a trait provides that returns another type, or an
/// associated constant. A declared variant of the enum is the type itself.
fn a_variant_shaped_path_names_no_declared_variant(
    test: &TestSummary,
    impl_type: &str,
    index: &RustIndex,
) -> bool {
    let body = test.body.as_str();
    let prefix = format!("{impl_type}::");
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    body.match_indices(&prefix).any(|(at, _)| {
        if body[..at].ends_with(ident) {
            return false;
        }
        let rest = &body[at + prefix.len()..];
        let end = rest.find(|ch: char| !ident(ch)).unwrap_or(rest.len());
        let name = &rest[..end];
        name.starts_with(|ch: char| ch.is_uppercase())
            && !rest[end..].starts_with("::")
            && !an_enum_declares_the_variant(impl_type, name, index)
    })
}

/// Whether some `enum impl_type { .. }` in an indexed file lists `variant`.
fn an_enum_declares_the_variant(impl_type: &str, variant: &str, index: &RustIndex) -> bool {
    index.files().values().any(|facts| {
        let source = &facts.data().source;
        if !source.contains(impl_type) || !source.contains(variant) {
            return false;
        }
        let masked = super::mask_comments_and_strings(source);
        super::super::owner_pin::whole_word_offsets(&masked, "enum")
            .into_iter()
            .any(|offset| {
                let rest = masked[offset + "enum".len()..].trim_start();
                let Some(after_name) = rest.strip_prefix(impl_type) else {
                    return false;
                };
                if after_name.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_') {
                    return false;
                }
                let Some(open) = after_name.find('{') else {
                    return false;
                };
                let bytes = after_name.as_bytes();
                let mut depth = 0usize;
                let close = (open..bytes.len()).find(|&at| match bytes[at] {
                    b'{' => {
                        depth += 1;
                        false
                    }
                    b'}' => {
                        depth -= 1;
                        depth == 0
                    }
                    _ => false,
                });
                close.is_some_and(|close| declares_a_variant(&after_name[open + 1..close], variant))
            })
    })
}

/// Whether the inside of an enum's braces declares `variant`: the name at
/// the top level, right after the opening brace, a comma or an attribute.
/// A field type (`Square(Make)`) or a discriminant expression is not a
/// declaration.
fn declares_a_variant(body: &str, variant: &str) -> bool {
    super::super::owner_pin::whole_word_offsets(body, variant)
        .into_iter()
        .any(|offset| {
            let bytes = body.as_bytes();
            let mut depth = 0usize;
            for at in 0..offset {
                match bytes[at] {
                    b'(' | b'[' | b'{' | b'<' => depth += 1,
                    b'>' if at > 0 && bytes[at - 1] == b'-' => {}
                    b')' | b']' | b'}' | b'>' => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
            let before = body[..offset].trim_end();
            depth == 0 && (before.is_empty() || before.ends_with([',', ']']))
        })
}

/// The top-level generic arguments of a self type (`Square<u32>` gives
/// `["u32"]`), or `None` when it has none.
fn generic_arguments(self_ty: &str) -> Option<Vec<String>> {
    let open = self_ty.find('<')?;
    let close = self_ty.rfind('>')?;
    let inner = self_ty.get(open + 1..close)?;
    let mut arguments = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (at, ch) in inner.char_indices() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                arguments.push(inner[start..at].trim().to_string());
                start = at + 1;
            }
            _ => {}
        }
    }
    arguments.push(inner[start..].trim().to_string());
    arguments.retain(|argument| !argument.is_empty());
    (!arguments.is_empty()).then_some(arguments)
}

/// Whether the workspace implements `Deref` for the type. Without the
/// owner's trait in scope, method-call syntax keeps probing through the
/// dereference target, whose own method of the name then runs; this does
/// not read which traits the test has in scope. A `Deref` impl whose self
/// type name the workspace does not declare as one type may name the type
/// through an alias (`type View = Square; impl Deref for View`).
fn the_type_derefs(impl_type: &str, index: &RustIndex) -> bool {
    index.functions().iter().any(|function| {
        function.name == "deref"
            && matches!(&function.item.container, FunctionContainer::TraitImpl { trait_path, self_ty, .. }
                if impl_trait_name_from_path(trait_path) == "Deref"
                    && on_the_same_type(self_ty, impl_type, index))
    })
}

/// Whether the owner takes `self` by value and some call of its name has a
/// receiver written as a borrow (`(&mut sq).area()`). Probing starts at the
/// borrow, where an impl of the trait for `&mut T` takes `self` by value
/// first, and such an impl may be written by a macro the index does not
/// list.
fn a_borrowed_receiver_meets_a_by_value_owner(test: &TestSummary, owner: &FunctionSummary) -> bool {
    if super::dispatch_target::receiver_kind(&owner.body)
        != Some(super::dispatch_target::ReceiverKind::Value)
    {
        return false;
    }
    let name = owner.name.strip_prefix("r#").unwrap_or(&owner.name);
    // Comments and literals become spaces at the same offsets, so a comment
    // between the tokens reads as whitespace and a quoted `&` or paren does
    // not count.
    let masked = crate::analysis::extract::mask_comments_and_strings(&test.body);
    let body = masked.as_str();
    let bytes = body.as_bytes();
    // `).name(`, with any whitespace, comment or line break between the tokens.
    let closes = body.match_indices(name).filter_map(|(at, _)| {
        let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
        let before = &body[..at];
        let after = &body[at + name.len()..];
        if before.chars().next_back().is_some_and(word) || !after.trim_start().starts_with('(') {
            return None;
        }
        let before = before.trim_end().strip_suffix('.')?.trim_end();
        before.ends_with(')').then(|| before.len() - 1)
    });
    closes.into_iter().any(|close| {
        let mut depth = 0usize;
        let open = (0..=close).rev().find(|&at| match bytes[at] {
            b')' => {
                depth += 1;
                false
            }
            b'(' => {
                depth = depth.saturating_sub(1);
                depth == 0
            }
            _ => false,
        });
        // Grouping parentheses (`((&mut x)).name()`) wrap the same borrow.
        open.is_some_and(|open| {
            let mut inner = body[open + 1..close].trim_start();
            while let Some(rest) = inner.strip_prefix('(') {
                inner = rest.trim_start();
            }
            inner.starts_with('&')
        })
    })
}

/// Whether an indexed method named like `owner` could take a method call on
/// a value of `impl_type` instead of `owner`.
///
/// Another impl of the owner's own trait never does: one trait method
/// selects its impl by the receiver's type, and the declaration's default is
/// what the owner overrides. Every other same-named method is read by where
/// it sits. One on the same type takes or contests the call (an inherent
/// twin, another trait's method, a sibling instantiation). A default body of
/// another trait reaches the type through an impl block that lists no
/// method. A container the parser did not establish is not ruled out.
fn another_method_may_take_the_call(
    owner: &FunctionSummary,
    owner_trait: &str,
    impl_type: &str,
    index: &RustIndex,
) -> bool {
    let functions = index.functions();
    let name = owner.name.strip_prefix("r#").unwrap_or(&owner.name);
    let positions = index
        .call_identity_memos
        .function_positions_named(index, name);
    let rivals = || {
        positions
            .iter()
            .filter_map(|&position| functions.get(position))
            .filter(|function| function.id != owner.id)
    };
    // Two traits can share a last path segment (`Shape` and `other::Shape`).
    // The owner overrides one declaration of the name, so a second one under
    // the owner trait's name is another trait's method.
    let declared_under_the_owner_traits_name = rivals()
        .filter(|function| {
            matches!(&function.item.container, FunctionContainer::Trait { trait_name }
                if impl_trait_name_from_path(trait_name) == owner_trait)
        })
        .count();
    declared_under_the_owner_traits_name > 1
        || rivals().any(|function| match &function.item.container {
            FunctionContainer::Free | FunctionContainer::Local => false,
            FunctionContainer::Unknown => true,
            // Coherence allows the owner's trait one impl per type, so its
            // impl under another declared type's name is for another type. An
            // alias may name another instantiation of the owner's generic type
            // (`type Tile = Square<u16>; impl Measure for Tile`), which the
            // name-typed receiver cannot tell apart.
            FunctionContainer::TraitImpl {
                trait_path,
                self_ty,
                ..
            } if impl_trait_name_from_path(trait_path) == owner_trait => {
                compact_impl_type_name(self_ty).is_none_or(|rival| {
                    rival == impl_type
                        || super::super::implicit_call::workspace_renames_type(&rival, index)
                })
            }
            FunctionContainer::Inherent { self_ty }
            | FunctionContainer::TraitImpl { self_ty, .. } => {
                on_the_same_type(self_ty, impl_type, index)
            }
            FunctionContainer::Trait { trait_name } => {
                impl_trait_name_from_path(trait_name) != owner_trait && function.item.has_body
            }
        })
}

/// Whether a trait of the standard library has a method of this name.
///
/// The index lists workspace methods only. A standard trait reaches a
/// workspace type through an impl or a blanket impl (`Into`, `IntoIterator`
/// for an `Iterator`, `ToString` for a `Display`), and its provided methods
/// are written nowhere in the workspace. Where one takes the receiver at an
/// earlier probing step than the owner (`Iterator::count(self)` before a
/// `fn count(&self)`), the call runs it. Reading that needs the type's whole
/// impl set, so the name alone withholds the relation. An owner that is the
/// standard trait's own impl is withheld too: its trait is known here by its
/// last path segment, which a workspace trait can share. A dependency's
/// trait is not listed here and remains unread.
/// Whether a primitive self type (`impl Loud for str`) has an inherent method
/// of the name. Rust's method probe picks an inherent method before any trait
/// method, so `"ab".to_uppercase()` runs `str::to_uppercase` even beside
/// `impl Loud for str { fn to_uppercase(&self) .. }` (#17944 review). The
/// list is the union over every primitive family, so a name here only
/// withholds.
pub(super) fn a_primitive_inherent_method_names_the_method(name: &str) -> bool {
    let name = name.strip_prefix("r#").unwrap_or(name);
    PRIMITIVE_INHERENT_METHODS.binary_search(&name).is_ok()
}

/// Public inherent method names of `str`, `char`, `bool` and the integer and
/// float primitives in the 1.100.0 standard library (`core` and `alloc`
/// `impl str`, `core::char::methods`, `core::bool`, `core::num` and
/// `std::num`), sorted for `binary_search`. Unstable methods are listed too.
const PRIMITIVE_INHERENT_METHODS: &[&str] = &[
    "abs",
    "abs_diff",
    "abs_sub",
    "acos",
    "acosh",
    "algebraic_add",
    "algebraic_div",
    "algebraic_mul",
    "algebraic_rem",
    "algebraic_sub",
    "as_ascii",
    "as_ascii_unchecked",
    "as_bytes",
    "as_bytes_mut",
    "as_mut_ptr",
    "as_ptr",
    "as_str",
    "asin",
    "asinh",
    "atan",
    "atan2",
    "atanh",
    "bit_width",
    "borrowing_sub",
    "bytes",
    "can_not_overflow",
    "carrying_add",
    "carrying_carryless_mul",
    "carrying_mul",
    "carrying_mul_add",
    "carryless_mul",
    "case",
    "cast",
    "cast_signed",
    "cast_unsigned",
    "cbrt",
    "ceil",
    "ceil_char_boundary",
    "char_indices",
    "chars",
    "checked_abs",
    "checked_add",
    "checked_add_signed",
    "checked_add_unsigned",
    "checked_cast",
    "checked_cast_signed",
    "checked_cast_unsigned",
    "checked_div",
    "checked_div_euclid",
    "checked_div_exact",
    "checked_ilog",
    "checked_ilog10",
    "checked_ilog2",
    "checked_isqrt",
    "checked_mul",
    "checked_neg",
    "checked_next_multiple_of",
    "checked_next_power_of_two",
    "checked_pow",
    "checked_rem",
    "checked_rem_euclid",
    "checked_shl",
    "checked_shr",
    "checked_signed_diff",
    "checked_sub",
    "checked_sub_signed",
    "checked_sub_unsigned",
    "checked_truncate",
    "clamp",
    "clamp_magnitude",
    "clamp_to",
    "classify",
    "contains",
    "convert_while_ascii",
    "copy_from_str",
    "copysign",
    "cos",
    "cosh",
    "count_ones",
    "count_zeros",
    "decode_utf16",
    "deposit_bits",
    "div_ceil",
    "div_euclid",
    "div_exact",
    "div_floor",
    "encode_utf16",
    "encode_utf16_raw",
    "encode_utf8",
    "encode_utf8_raw",
    "encode_utf8_raw_unchecked",
    "ends_with",
    "eq_ignore_ascii_case",
    "eq_ignore_case_unnormalized",
    "erf",
    "erfc",
    "escape_ascii",
    "escape_debug",
    "escape_default",
    "escape_unicode",
    "exp",
    "exp2",
    "exp_m1",
    "extract_bits",
    "find",
    "floor",
    "floor_char_boundary",
    "fract",
    "from_ascii_bytes",
    "from_ascii_bytes_radix",
    "from_be",
    "from_be_bytes",
    "from_bits",
    "from_boxed_utf8_unchecked",
    "from_digit",
    "from_le",
    "from_le_bytes",
    "from_ne_bytes",
    "from_str_radix",
    "from_u32",
    "from_u32_unchecked",
    "from_utf8",
    "from_utf8_mut",
    "from_utf8_unchecked",
    "from_utf8_unchecked_mut",
    "funnel_shl",
    "funnel_shr",
    "gamma",
    "get",
    "get_mut",
    "get_unchecked",
    "get_unchecked_mut",
    "highest_one",
    "hypot",
    "ilog",
    "ilog10",
    "ilog2",
    "into_boxed_bytes",
    "into_string",
    "is_alphabetic",
    "is_alphanumeric",
    "is_ascii",
    "is_ascii_alphabetic",
    "is_ascii_alphanumeric",
    "is_ascii_control",
    "is_ascii_digit",
    "is_ascii_graphic",
    "is_ascii_hexdigit",
    "is_ascii_lowercase",
    "is_ascii_octdigit",
    "is_ascii_punctuation",
    "is_ascii_uppercase",
    "is_ascii_whitespace",
    "is_assigned",
    "is_case_ignorable",
    "is_cased",
    "is_char_boundary",
    "is_control",
    "is_default_ignorable",
    "is_digit",
    "is_empty",
    "is_finite",
    "is_infinite",
    "is_lowercase",
    "is_multiple_of",
    "is_nan",
    "is_negative",
    "is_normal",
    "is_numeric",
    "is_positive",
    "is_power_of_two",
    "is_private_use",
    "is_sign_negative",
    "is_sign_positive",
    "is_subnormal",
    "is_titlecase",
    "is_uppercase",
    "is_utf16_surrogate",
    "is_whitespace",
    "isolate_highest_one",
    "isolate_lowest_one",
    "isqrt",
    "leading_ones",
    "leading_zeros",
    "len",
    "len_utf16",
    "len_utf8",
    "lines",
    "lines_any",
    "ln",
    "ln_1p",
    "ln_gamma",
    "log",
    "log10",
    "log2",
    "lowest_one",
    "make_ascii_lowercase",
    "make_ascii_uppercase",
    "match_indices",
    "matches",
    "max",
    "max_value",
    "maximum",
    "midpoint",
    "min",
    "min_value",
    "minimum",
    "mul_add",
    "nan_to",
    "next_down",
    "next_multiple_of",
    "next_power_of_two",
    "next_up",
    "ok_or",
    "ok_or_else",
    "overflowing_abs",
    "overflowing_add",
    "overflowing_add_signed",
    "overflowing_add_unsigned",
    "overflowing_div",
    "overflowing_div_euclid",
    "overflowing_mul",
    "overflowing_neg",
    "overflowing_pow",
    "overflowing_rem",
    "overflowing_rem_euclid",
    "overflowing_shl",
    "overflowing_shr",
    "overflowing_sub",
    "overflowing_sub_signed",
    "overflowing_sub_unsigned",
    "parse",
    "pow",
    "powf",
    "powi",
    "recip",
    "rem_euclid",
    "repeat",
    "replace",
    "replacen",
    "reverse_bits",
    "rfind",
    "rmatch_indices",
    "rmatches",
    "rotate_left",
    "rotate_right",
    "round",
    "round_ties_even",
    "rsplit",
    "rsplit_once",
    "rsplit_terminator",
    "rsplitn",
    "saturating_abs",
    "saturating_add",
    "saturating_add_signed",
    "saturating_add_unsigned",
    "saturating_cast",
    "saturating_cast_signed",
    "saturating_cast_unsigned",
    "saturating_div",
    "saturating_mul",
    "saturating_neg",
    "saturating_pow",
    "saturating_sub",
    "saturating_sub_signed",
    "saturating_sub_unsigned",
    "saturating_truncate",
    "shl_exact",
    "shr_exact",
    "signum",
    "sin",
    "sin_cos",
    "sinh",
    "slice_mut_unchecked",
    "slice_unchecked",
    "split",
    "split_ascii_whitespace",
    "split_at",
    "split_at_checked",
    "split_at_mut",
    "split_at_mut_checked",
    "split_inclusive",
    "split_once",
    "split_terminator",
    "split_whitespace",
    "splitn",
    "sqrt",
    "starts_with",
    "strict_abs",
    "strict_add",
    "strict_add_signed",
    "strict_add_unsigned",
    "strict_cast",
    "strict_cast_signed",
    "strict_cast_unsigned",
    "strict_div",
    "strict_div_euclid",
    "strict_mul",
    "strict_neg",
    "strict_pow",
    "strict_rem",
    "strict_rem_euclid",
    "strict_shl",
    "strict_shr",
    "strict_sub",
    "strict_sub_signed",
    "strict_sub_unsigned",
    "strip_circumfix",
    "strip_prefix",
    "strip_suffix",
    "substr_range",
    "swap_bytes",
    "tan",
    "tanh",
    "then",
    "then_some",
    "to_ascii_lowercase",
    "to_ascii_uppercase",
    "to_be",
    "to_be_bytes",
    "to_bits",
    "to_casefold_unnormalized",
    "to_degrees",
    "to_digit",
    "to_int_checked",
    "to_int_saturating",
    "to_int_strict",
    "to_int_unchecked",
    "to_le",
    "to_le_bytes",
    "to_lowercase",
    "to_ne_bytes",
    "to_radians",
    "to_titlecase",
    "to_u32",
    "to_uppercase",
    "toggle",
    "total_cmp",
    "trailing_ones",
    "trailing_zeros",
    "trim",
    "trim_ascii",
    "trim_ascii_end",
    "trim_ascii_start",
    "trim_end",
    "trim_end_matches",
    "trim_left",
    "trim_left_matches",
    "trim_matches",
    "trim_prefix",
    "trim_right",
    "trim_right_matches",
    "trim_start",
    "trim_start_matches",
    "trim_suffix",
    "trunc",
    "truncate",
    "unbounded_shl",
    "unbounded_shr",
    "unchecked_add",
    "unchecked_cast",
    "unchecked_disjoint_bitor",
    "unchecked_div_exact",
    "unchecked_funnel_shl",
    "unchecked_funnel_shr",
    "unchecked_mul",
    "unchecked_neg",
    "unchecked_shl",
    "unchecked_shl_exact",
    "unchecked_shr",
    "unchecked_shr_exact",
    "unchecked_sub",
    "unsigned_abs",
    "widen",
    "widening_carryless_mul",
    "widening_mul",
    "word_to_titlecase",
    "wrapping_abs",
    "wrapping_add",
    "wrapping_add_signed",
    "wrapping_add_unsigned",
    "wrapping_cast",
    "wrapping_div",
    "wrapping_div_euclid",
    "wrapping_mul",
    "wrapping_neg",
    "wrapping_next_power_of_two",
    "wrapping_pow",
    "wrapping_rem",
    "wrapping_rem_euclid",
    "wrapping_shl",
    "wrapping_shr",
    "wrapping_sub",
    "wrapping_sub_signed",
    "wrapping_sub_unsigned",
];

fn a_standard_trait_names_the_method(name: &str) -> bool {
    let name = name.strip_prefix("r#").unwrap_or(name);
    STANDARD_TRAIT_METHODS
        .iter()
        .any(|(_, methods)| methods.contains(&name))
}

/// Method names of standard library traits a workspace type commonly
/// implements or receives by a blanket impl, by the trait's last path
/// segment. Unstable methods are listed too: a name here only withholds.
const STANDARD_TRAIT_METHODS: &[(&str, &[&str])] = &[
    (
        "Iterator",
        &[
            "next",
            "next_chunk",
            "size_hint",
            "count",
            "last",
            "advance_by",
            "nth",
            "step_by",
            "chain",
            "zip",
            "intersperse",
            "intersperse_with",
            "map",
            "for_each",
            "filter",
            "filter_map",
            "enumerate",
            "peekable",
            "skip_while",
            "take_while",
            "map_while",
            "skip",
            "take",
            "scan",
            "flat_map",
            "flatten",
            "map_windows",
            "fuse",
            "inspect",
            "by_ref",
            "collect",
            "try_collect",
            "collect_into",
            "partition",
            "partition_in_place",
            "is_partitioned",
            "try_fold",
            "try_for_each",
            "fold",
            "reduce",
            "try_reduce",
            "all",
            "any",
            "find",
            "find_map",
            "try_find",
            "position",
            "rposition",
            "max",
            "min",
            "max_by_key",
            "max_by",
            "min_by_key",
            "min_by",
            "rev",
            "unzip",
            "copied",
            "cloned",
            "cycle",
            "array_chunks",
            "sum",
            "product",
            "cmp",
            "cmp_by",
            "partial_cmp",
            "partial_cmp_by",
            "eq",
            "eq_by",
            "ne",
            "lt",
            "le",
            "gt",
            "ge",
            "is_sorted",
            "is_sorted_by",
            "is_sorted_by_key",
        ],
    ),
    (
        "DoubleEndedIterator",
        &[
            "next_back",
            "advance_back_by",
            "nth_back",
            "try_rfold",
            "rfold",
            "rfind",
        ],
    ),
    ("ExactSizeIterator", &["len", "is_empty"]),
    ("IntoIterator", &["into_iter"]),
    ("Into", &["into"]),
    ("TryInto", &["try_into"]),
    ("ToOwned", &["to_owned", "clone_into"]),
    ("ToString", &["to_string"]),
    ("Clone", &["clone", "clone_from"]),
    ("PartialEq", &["eq", "ne"]),
    ("PartialOrd", &["partial_cmp", "lt", "le", "gt", "ge"]),
    ("Ord", &["cmp", "max", "min", "clamp"]),
    ("Borrow", &["borrow"]),
    ("BorrowMut", &["borrow_mut"]),
    ("AsRef", &["as_ref"]),
    ("AsMut", &["as_mut"]),
    ("Deref", &["deref"]),
    ("DerefMut", &["deref_mut"]),
    ("Hash", &["hash", "hash_slice"]),
    (
        "Hasher",
        &[
            "finish",
            "write",
            "write_u8",
            "write_u16",
            "write_u32",
            "write_u64",
            "write_u128",
            "write_usize",
            "write_i8",
            "write_i16",
            "write_i32",
            "write_i64",
            "write_i128",
            "write_isize",
            "write_length_prefix",
            "write_str",
        ],
    ),
    ("Extend", &["extend", "extend_one", "extend_reserve"]),
    ("Any", &["type_id"]),
    ("Error", &["source", "description", "cause", "provide"]),
    ("Display", &["fmt"]),
    ("Debug", &["fmt"]),
    ("Future", &["poll"]),
    ("IntoFuture", &["into_future"]),
    ("Drop", &["drop"]),
    ("Fn", &["call"]),
    ("FnMut", &["call_mut"]),
    ("FnOnce", &["call_once"]),
    ("ToSocketAddrs", &["to_socket_addrs"]),
    // `fmt::Write` and `io::Write` share the last segment.
    (
        "Write",
        &[
            "write_str",
            "write_char",
            "write_fmt",
            "write",
            "write_vectored",
            "is_write_vectored",
            "flush",
            "write_all",
            "write_all_vectored",
            "by_ref",
        ],
    ),
    (
        "Read",
        &[
            "read",
            "read_vectored",
            "is_read_vectored",
            "read_to_end",
            "read_to_string",
            "read_exact",
            "read_buf",
            "read_buf_exact",
            "by_ref",
            "bytes",
            "chain",
            "take",
        ],
    ),
    (
        "Seek",
        &[
            "seek",
            "rewind",
            "stream_len",
            "stream_position",
            "seek_relative",
        ],
    ),
    (
        "BufRead",
        &[
            "fill_buf",
            "consume",
            "has_data_left",
            "read_until",
            "skip_until",
            "read_line",
            "split",
            "lines",
        ],
    ),
    ("Add", &["add"]),
    ("Sub", &["sub"]),
    ("Mul", &["mul"]),
    ("Div", &["div"]),
    ("Rem", &["rem"]),
    ("Neg", &["neg"]),
    ("Not", &["not"]),
    ("BitAnd", &["bitand"]),
    ("BitOr", &["bitor"]),
    ("BitXor", &["bitxor"]),
    ("Shl", &["shl"]),
    ("Shr", &["shr"]),
    ("AddAssign", &["add_assign"]),
    ("SubAssign", &["sub_assign"]),
    ("MulAssign", &["mul_assign"]),
    ("DivAssign", &["div_assign"]),
    ("RemAssign", &["rem_assign"]),
    ("BitAndAssign", &["bitand_assign"]),
    ("BitOrAssign", &["bitor_assign"]),
    ("BitXorAssign", &["bitxor_assign"]),
    ("ShlAssign", &["shl_assign"]),
    ("ShrAssign", &["shr_assign"]),
    ("Index", &["index"]),
    ("RangeBounds", &["start_bound", "end_bound", "contains"]),
    // `std::os::unix::fs::FileExt` provides `read_exact_at` and
    // `write_all_at` over the two required methods; the Windows trait of the
    // same name has `seek_read` and `seek_write`.
    (
        "FileExt",
        &[
            "read_at",
            "read_vectored_at",
            "read_buf_at",
            "read_exact_at",
            "read_buf_exact_at",
            "write_at",
            "write_vectored_at",
            "write_all_at",
            "seek_read",
            "seek_write",
        ],
    ),
    ("IndexMut", &["index_mut"]),
];

/// Whether a rival's self type is, or cannot be told from, `impl_type`. A
/// rival under another name is another type only when the workspace declares
/// a `struct`, `enum` or `union` of that name and no alias or renamed import
/// of it: `type Tile = Square;` or `use crate::Square as Tile;` names the same
/// type, also when some other module declares a `struct Tile`.
fn on_the_same_type(self_ty: &str, impl_type: &str, index: &RustIndex) -> bool {
    compact_impl_type_name(self_ty).is_none_or(|rival| {
        rival == impl_type || !super::super::implicit_call::workspace_declares_type(&rival, index)
    })
}

#[cfg(test)]
mod tests;
