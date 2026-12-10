//! Proofs for the `use super::Name;` tuple-struct import predicate (#18914)
//! on parsed `use` items. The end-to-end relation, with the cross-file
//! control, is pinned in `crates/ripr/tests/parent_tuple_struct_import.rs`.

use super::imports_parent_tuple_struct;
use ra_ap_syntax::{AstNode, Edition, SourceFile, ast};

/// Whether the first `use` item inside `source` passes the predicate for
/// `name`.
fn first_use_exempt(source: &str, name: &str) -> Result<bool, String> {
    let file = SourceFile::parse(source, Edition::CURRENT).tree();
    let item = file
        .syntax()
        .descendants()
        .find_map(ast::Use::cast)
        .ok_or("setup: no use item")?;
    Ok(imports_parent_tuple_struct(&item, name))
}

const ROOT_TUPLE: &str = "pub struct Wrap(pub u32);\n";

fn in_test_module(root: &str, import: &str) -> String {
    format!("{root}\nmod tests {{\n    {import}\n}}\n")
}

#[test]
fn given_super_import_of_root_tuple_struct_then_exempt() -> Result<(), String> {
    for import in [
        "use super::Wrap;",
        "use super::{Wrap};",
        "use super::{Other, Wrap};",
        "use super :: Wrap ;",
        "use super::r#Wrap;",
    ] {
        if !first_use_exempt(&in_test_module(ROOT_TUPLE, import), "Wrap")? {
            return Err(format!("expected `{import}` to be exempt"));
        }
    }
    Ok(())
}

#[test]
fn given_other_import_shapes_then_not_exempt() -> Result<(), String> {
    for import in [
        // Not through `super`: may name another module's free function.
        "use crate::other::Wrap;",
        "use other::Wrap;",
        "use self::Wrap;",
        // A rename binds another name, or binds `Wrap` to something else.
        "use super::Wrap as W;",
        "use super::Other as Wrap;",
        // A glob beside it, or two leaves binding the name.
        "use super::{Wrap, *};",
        "use super::{Wrap, inner::Wrap};",
        // Deeper than the parent module.
        "use super::inner::Wrap;",
        "use super::super::Wrap;",
    ] {
        if first_use_exempt(&in_test_module(ROOT_TUPLE, import), "Wrap")? {
            return Err(format!("expected `{import}` to stay refused"));
        }
    }
    Ok(())
}

#[test]
fn given_root_without_tuple_struct_then_not_exempt() -> Result<(), String> {
    for root in [
        // A record or unit struct has no constructor function.
        "pub struct Wrap { pub v: u32 }\n",
        "pub struct Wrap;\n",
        // A free function of that name is what the refusal guards against.
        "pub fn Wrap(v: u32) -> u32 { v }\n",
        // The tuple struct lives in a nested module, not the root.
        "pub mod inner { pub struct Wrap(pub u32); }\n",
        "",
    ] {
        if first_use_exempt(&in_test_module(root, "use super::Wrap;"), "Wrap")? {
            return Err(format!("expected root `{root}` to keep the refusal"));
        }
    }
    Ok(())
}

#[test]
fn given_use_outside_a_root_inline_module_then_not_exempt() -> Result<(), String> {
    // At the root itself, and two inline modules deep, `super` is not the
    // root that declares the struct.
    let at_root = format!("{ROOT_TUPLE}use super::Wrap;\n");
    let nested = format!(
        "{ROOT_TUPLE}mod outer {{\n    mod tests {{\n        use super::Wrap;\n    }}\n}}\n"
    );
    let in_fn =
        format!("{ROOT_TUPLE}mod tests {{\n    fn f() {{\n        use super::Wrap;\n    }}\n}}\n");
    for source in [at_root, nested, in_fn] {
        if first_use_exempt(&source, "Wrap")? {
            return Err(format!("expected refusal for\n{source}"));
        }
    }
    Ok(())
}
