//! #21297: an `impl T` in a child module of the file that declares `T`.
//!
//! `src/lib.rs` declares `struct T` and mounts `mod part;`, and
//! `src/part.rs` holds `use crate::T;` with `impl T { .. }` beside its own
//! unit tests. The parent-chain check (#6950) read `struct T` in the parent
//! as a test-local type that hides the owner's, so no `T::name(..)` in those
//! tests was seen as a call of the owner. There is only one `T` here: the
//! `impl` itself takes its name from that parent.
//!
//! A file's root takes the bare name `T` from one ancestor module's root when
//! all of these hold:
//!
//! - the file's module chain is resolved and made of file-level `mod` items
//!   only (no `include!`, no unresolved parent);
//! - no item anywhere in the file is itself named `T`;
//! - the file's top-level `use` items bind `T` by one plain path, or bind it
//!   by no path and hold a glob, and that path or glob is spelled from
//!   `crate` or `super` and names exactly the ancestor's root;
//! - for a glob, the file calls no macro at its top level, since the items
//!   such a call writes would win over the glob;
//! - the ancestor's root declares `T` once, as a `struct`, `enum` or `union`
//!   written out in the source.
//!
//! Anything else keeps the refusal. Static evidence only.

use super::*;

/// Whether the owner sits in a top-level `impl` whose self type `base` is
/// the type `parent_file` declares at its root.
pub(super) fn owner_impl_takes_type_from(
    index: &RustIndex,
    owner: OwnerScope<'_>,
    parent_file: &Path,
    base: &str,
) -> bool {
    if owner.file == parent_file {
        return false;
    }
    let Some(snapshot) = index.source_syntax.get(index, owner.file) else {
        return false;
    };
    // Every related test asks this for the same owner and parent. The unnamed
    // entry in the last slot keeps the key apart from a test-shadow key, whose
    // owner always has a name.
    let key = (
        owner.name.to_string(),
        owner.start_line,
        owner.start_line,
        base.to_string(),
        false,
        Some((parent_file.to_path_buf(), String::new(), 0)),
    );
    snapshot.shadow_answer(key, || {
        let Some(tree) = snapshot.tree() else {
            return false;
        };
        let mut impls = tree
            .syntax()
            .children()
            .filter_map(ast::Impl::cast)
            .filter(|item| {
                let range = item.syntax().text_range();
                snapshot.line(range.start()) <= owner.start_line
                    && owner.start_line <= snapshot.line(range.end())
            });
        let (Some(item), None) = (impls.next(), impls.next()) else {
            return false;
        };
        impl_self_name(&item).is_some_and(|name| name == strip_raw(base))
            && ancestor_supplying_type(index, owner.file, base).as_deref() == Some(parent_file)
    })
}

/// The bare name of an `impl`'s self type (`T` in `impl T`, `impl T<A>` and
/// `impl Trait for T`), or `None` for any other spelling.
fn impl_self_name(item: &ast::Impl) -> Option<String> {
    let ast::Type::PathType(ty) = item.self_ty()? else {
        return None;
    };
    let path = ty.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    let name = path.segment()?.name_ref()?.text().to_string();
    Some(strip_raw(&name).to_string())
}

/// The ancestor file whose root declares the type that the bare name `name`
/// means at the root of `file`. See the module documentation for the rule.
pub(super) fn ancestor_supplying_type(
    index: &RustIndex,
    file: &Path,
    name: &str,
) -> Option<PathBuf> {
    let name = strip_raw(name);
    let chain = &index.files().get(file)?.role_provenance;
    if chain.earliest_unresolved_reason.is_some()
        || chain
            .edges
            .iter()
            .any(|edge| edge.kind != SourceRoleProvenanceEdgeKind::Module || edge.block_level)
    {
        return None;
    }
    let tree = index.source_syntax.get(index, file)?.tree()?;
    let root = tree.syntax();
    if root
        .descendants()
        .filter(|node| ast::Item::can_cast(node.kind()))
        .filter_map(ast::AnyHasName::cast)
        .filter_map(|item| item.name())
        .any(|found| strip_raw(&found.text()) == name)
    {
        return None;
    }
    let imports: Vec<UsePath> = root
        .children()
        .filter_map(ast::Use::cast)
        .flat_map(|item| flattened_use_paths(&item.syntax().text().to_string()))
        .collect();
    let (bindings, globs) = partition_name_uses(&imports, name);
    let ancestors: Vec<&Path> = chain
        .edges
        .iter()
        .map(|edge| edge.parent.as_path())
        .collect();
    let supplier = match bindings.as_slice() {
        [only] if only.alias.is_none() => {
            let (module, _) = only.path.rsplit_once("::")?;
            ancestor_named_by(&ancestors, module)?
        }
        [] if !root
            .children()
            .any(|item| ast::MacroCall::can_cast(item.kind())) =>
        {
            globs
                .iter()
                .filter_map(|glob| ancestor_named_by(&ancestors, glob.path.strip_suffix("::*")?))
                .find(|ancestor| declares_type_once(index, ancestor, name))?
        }
        _ => return None,
    };
    declares_type_once(index, supplier, name).then(|| supplier.to_path_buf())
}

/// The ancestor file whose root the module path `module` names from the root
/// of the child file: `crate` is the outermost one, and each `super` climbs
/// one. `ancestors` runs from the crate root to the direct parent.
fn ancestor_named_by<'a>(ancestors: &[&'a Path], module: &str) -> Option<&'a Path> {
    let module = module.strip_prefix("self::").unwrap_or(module);
    if module == "crate" {
        return ancestors.first().copied();
    }
    let segments: Vec<&str> = module.split("::").collect();
    if segments.iter().any(|segment| *segment != "super") {
        return None;
    }
    ancestors
        .len()
        .checked_sub(segments.len())
        .and_then(|at| ancestors.get(at))
        .copied()
}

/// Whether the root of `file` declares `name` by exactly one item, a
/// `struct`, `enum` or `union` written out there, and no import binds the
/// name beside it.
fn declares_type_once(index: &RustIndex, file: &Path, name: &str) -> bool {
    let Some(tree) = index
        .source_syntax
        .get(index, file)
        .and_then(|snapshot| snapshot.tree())
    else {
        return false;
    };
    let mut naming =
        tree.syntax()
            .children()
            .filter_map(ast::Item::cast)
            .filter(|item| match item {
                ast::Item::Use(item) => {
                    let imports = flattened_use_paths(&item.syntax().text().to_string());
                    !partition_name_uses(&imports, name).0.is_empty()
                }
                item => module_item_names_type(item, name),
            });
    matches!(
        (naming.next(), naming.next()),
        (
            Some(ast::Item::Struct(_) | ast::Item::Enum(_) | ast::Item::Union(_)),
            None
        )
    )
}
