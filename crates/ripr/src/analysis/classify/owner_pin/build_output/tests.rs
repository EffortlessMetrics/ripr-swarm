#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]

use super::*;

#[test]
fn only_a_plain_out_dir_path_is_build_output() {
    for call in [
        "include!(concat!(env!(\"OUT_DIR\"), \"/g.rs\"))",
        "include!(concat!(env!(\"OUT_DIR\"), \"/\", \"g.rs\"))",
        "include! ( concat! (\n    env!(\"OUT_DIR\"),\n    \"/g.rs\",\n) )",
    ] {
        assert!(includes_build_output(call), "{call}");
    }
    for call in [
        "include!(\"g.rs\")",
        "include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/g.rs\"))",
        "include!(concat!(env!(\"OUT_DIR\"), \"/../g.rs\"))",
        "include!(concat!(env!(\"OUT_DIR\")))",
        "include!(concat!(env!(\"OUT_DIR\"), name!(\"/g.rs\")))",
        "include!(concat!(\"/repo/\", env!(\"OUT_DIR\"), \"/g.rs\"))",
        "include!(env!(\"OUT_DIR\"))",
    ] {
        assert!(!includes_build_output(call), "{call}");
    }
}

#[test]
fn a_source_that_spells_a_mount_in_text_may_write_one() {
    for source in [
        "fn main() { write(\"#[path = \\\"{}\\\"] mod a;\"); }",
        "fn main() { write(r\"include!(\"); }",
        "fn main() { write(\"#[cfg_attr(unix, path)]\"); }",
        "fn main() { quote! { #[path = #p] mod a; } }",
        // A `cfg_attr` that names a path, or may (#23285).
        "fn main() { write(\"#[cfg_attr(unix, {}]\"); }",
        "fn main() { write(\"#[cfg_attr({}, path = 1)]\"); }",
        "fn main() { write(\"#[cfg_attr(unix, \"); }",
        "fn main() { write(\"#[cfg_attr\"); }",
        "fn main() { quote! { #[cfg_attr(unix, path = #p)] mod a; } }",
        "fn main() { quote! { #[cfg_attr(unix, #attribute)] mod #name; } }",
        "fn main() { quote::quote ! { #[path = \"b.rs\"] mod a; } }",
        // The rest of the attribute may come from elsewhere.
        "fn main() { write(\"#[path\"); write(REST); }",
        "fn main() { write(\"[path{}\"); }",
        "fn main() { write(\"[path/**/=\"); }",
        "fn main() { write(\"[path\\u{3d}\"); }",
        "fn main() { write(\"[path: string] #[path\\t=\"); }",
    ] {
        assert!(may_write_mounts(source), "{source}");
    }
    for source in [
        "fn main() { write(\"pub const N: u32 = 1;\"); }",
        "#[path = \"b.rs\"]\nmod a;\ninclude!(\"c.rs\");\n",
        "fn main() { write(\"include_str!(x) path={}\"); } // \"#[path]\"\n",
        "fn main() { quote! { std::path::Path }; }",
        // A `cfg_attr` that names no path, and one that is not quoted
        // (#23285).
        "use quote::quote;\n#[path = \"b.rs\"]\nmod a;\n",
        "use quote::quote;\n#[cfg_attr(unix, path = \"b.rs\")]\nmod a;\n",
        "fn main() { quote! { #(#cfg_attrs)* fn f() {} } }",
        "fn main() { quote! { #[cfg_attr(unix, derive(Debug))] mod a; } }",
        "fn main() { quote! { #[cfg_attr(unix, #attribute)] } }",
        "fn main() { write(\"#[cfg_attr(unix, derive(Debug))]\"); }",
        "fn main() { name.is_ident(\"cfg_attr\"); }",
        // A parameter list, an index and a slice (#23230).
        "fn main() { write(\"def open [path: string] { }\"); }",
        "fn main() { write(\"{original[path_end..]} [path] [path, x]\"); }",
    ] {
        assert!(!may_write_mounts(source), "{source}");
    }
}
