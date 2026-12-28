//! Proofs for tuple-struct import predicates (#18914, #21219) on parsed
//! `use` items. End-to-end relations are pinned in
//! `crates/ripr/tests/parent_tuple_struct_import.rs` and
//! `crates/ripr/tests/tuple_struct_crate_import.rs`.

use super::{
    import_may_bind_unique_tuple_constructor, imports_parent_tuple_struct,
    workspace_tuple_constructor_name_is_unique,
};
use crate::analysis::facts::build_index;
use crate::analysis::rust_index::RustIndex;
use ra_ap_syntax::{AstNode, Edition, SourceFile, ast};
use std::path::PathBuf;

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

fn unique_e_index(extra_lib: &str) -> Result<(RustIndex, PathBuf), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-parent-tuple-import-unique-{}",
        crate::testing::unique_temp_suffix()
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='shape'\nversion='0.0.0'\nedition='2024'\n",
    )
    .map_err(|error| error.to_string())?;
    let lib = format!(
        "mod enc;\npub use enc::E;\n{extra_lib}\nmod tests {{\n    use crate::enc::E;\n}}\n"
    );
    std::fs::write(root.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/enc.rs"), "pub struct E(u32);\n")
        .map_err(|error| error.to_string())?;
    let files = vec![PathBuf::from("src/lib.rs"), PathBuf::from("src/enc.rs")];
    let index = build_index(&root, &files)?;
    Ok((index, root))
}

fn import_exempt(source: &str, name: &str, index: &RustIndex) -> Result<bool, String> {
    let file = SourceFile::parse(source, Edition::CURRENT).tree();
    let item = file
        .syntax()
        .descendants()
        .find_map(ast::Use::cast)
        .ok_or("setup: no use item")?;
    Ok(import_may_bind_unique_tuple_constructor(
        &item,
        name,
        Some(index),
    ))
}

#[test]
fn workspace_unique_tuple_struct_accepts_crate_path_imports() -> Result<(), String> {
    let (index, root) = unique_e_index("")?;
    assert!(workspace_tuple_constructor_name_is_unique("E", &index));
    for import in [
        "use crate::enc::E;",
        "use crate::E;",
        "use crate::enc::*;",
        "use super::{E};",
    ] {
        let source = format!("mod tests {{\n    {import}\n}}\n");
        if !import_exempt(&source, "E", &index)? {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!("expected `{import}` to be exempt"));
        }
    }
    for import in ["use external_dep::E;", "use external_dep::*;"] {
        let source = format!("mod tests {{\n    {import}\n}}\n");
        if import_exempt(&source, "E", &index)? {
            let _ = std::fs::remove_dir_all(&root);
            return Err(format!("expected external `{import}` to stay refused"));
        }
    }
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn workspace_rival_meaning_refuses_crate_path_import_exemption() -> Result<(), String> {
    for extra in [
        "pub fn E(_: u32) -> u32 { 0 }\n",
        "pub const E: u32 = 0;\n",
        "pub mod dup { pub struct E(u32); }\n",
        "pub enum Choice { E(u32) }\n",
    ] {
        let (index, root) = unique_e_index(extra)?;
        let unique = workspace_tuple_constructor_name_is_unique("E", &index);
        let _ = std::fs::remove_dir_all(&root);
        if unique {
            return Err(format!("expected rival `{extra}` to break uniqueness"));
        }
    }
    let (index, root) = unique_e_index("")?;
    let rename_refused = !import_exempt("mod tests { use crate::other::X as E; }\n", "E", &index)?;
    let _ = std::fs::remove_dir_all(root);
    if !rename_refused {
        return Err("a foreign rename must stay refused".to_string());
    }
    Ok(())
}
