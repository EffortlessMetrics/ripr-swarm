#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;
use std::fs;

fn temp_crate(name: &str, files: &[(&str, &str)]) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join(format!("ripr-5616-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"gate5616\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\nextra = []\n",
    )
    .map_err(|err| err.to_string())?;
    for (path, text) in files {
        let file = root.join(path);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(file, text).map_err(|err| err.to_string())?;
    }
    Ok(root)
}

#[test]
fn parent_feature_gate_on_mod_extra_refuses() -> Result<(), String> {
    let root = temp_crate(
        "extra",
        &[
            ("src/lib.rs", "#[cfg(feature = \"extra\")]\nmod extra;\n"),
            (
                "src/extra.rs",
                "pub fn f(n: u8) -> u8 { if n > 5 { 1 } else { 0 } }\n",
            ),
        ],
    )?;
    assert!(owner_gated_by_parent_mod_declarations(
        &root,
        Path::new("src/extra.rs")
    ));
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn ungated_mod_extra_is_not_refused() -> Result<(), String> {
    let root = temp_crate(
        "plain",
        &[
            ("src/lib.rs", "mod extra;\n"),
            (
                "src/extra.rs",
                "pub fn f(n: u8) -> u8 { if n > 5 { 1 } else { 0 } }\n",
            ),
        ],
    )?;
    assert!(!owner_gated_by_parent_mod_declarations(
        &root,
        Path::new("src/extra.rs")
    ));
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn cfg_test_mod_parent_is_not_a_gate() -> Result<(), String> {
    let root = temp_crate(
        "testmod",
        &[
            ("src/lib.rs", "#[cfg(test)]\nmod extra;\n"),
            (
                "src/extra.rs",
                "pub fn f(n: u8) -> u8 { if n > 5 { 1 } else { 0 } }\n",
            ),
        ],
    )?;
    assert!(!owner_gated_by_parent_mod_declarations(
        &root,
        Path::new("src/extra.rs")
    ));
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn nested_chain_refuses_when_intermediate_mod_is_gated() -> Result<(), String> {
    let root = temp_crate(
        "nested",
        &[
            ("src/lib.rs", "#[cfg(feature = \"a\")]\nmod a;\n"),
            ("src/a.rs", "mod b;\n"),
            (
                "src/a/b.rs",
                "pub fn f(n: u8) -> u8 { if n > 5 { 1 } else { 0 } }\n",
            ),
        ],
    )?;
    assert!(owner_gated_by_parent_mod_declarations(
        &root,
        Path::new("src/a/b.rs")
    ));
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn inline_parent_mod_gate_in_lib_rs_is_seen() -> Result<(), String> {
    let root = temp_crate(
        "inline",
        &[
            (
                "src/lib.rs",
                "mod a {\n    #[cfg(feature = \"extra\")]\n    mod b;\n}\n",
            ),
            (
                "src/a/b.rs",
                "pub fn f(n: u8) -> u8 { if n > 5 { 1 } else { 0 } }\n",
            ),
        ],
    )?;
    assert!(owner_gated_by_parent_mod_declarations(
        &root,
        Path::new("src/a/b.rs")
    ));
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn complementary_mod_declarations_keep_plain_test_route_open() -> Result<(), String> {
    let root = temp_crate(
        "complement",
        &[
            ("src/lib.rs", "#[cfg(any())]\nmod extra;\nmod extra;\n"),
            (
                "src/extra.rs",
                "pub fn f(n: u8) -> u8 { if n > 5 { 1 } else { 0 } }\n",
            ),
        ],
    )?;
    assert!(!owner_gated_by_parent_mod_declarations(
        &root,
        Path::new("src/extra.rs")
    ));
    let _ = fs::remove_dir_all(root);
    Ok(())
}

/// #14230: a declaring file is read as the index reads it. A leading BOM
/// (common from Windows editors) used to fail the clean parse, so the
/// parent `#[cfg]` gate was missed; CRLF line endings keep the gate too.
#[test]
fn bom_or_crlf_declaring_file_keeps_its_parent_gate() -> Result<(), String> {
    let owner = "pub fn f(n: u8) -> u8 { if n > 5 { 1 } else { 0 } }\n";
    for (name, lib) in [
        ("bom", "\u{feff}#[cfg(feature = \"extra\")]\nmod extra;\n"),
        ("crlf", "#[cfg(feature = \"extra\")]\r\nmod extra;\r\n"),
    ] {
        let root = temp_crate(
            &format!("lib-{name}"),
            &[("src/lib.rs", lib), ("src/extra.rs", owner)],
        )?;
        assert!(
            owner_gated_by_parent_mod_declarations(&root, Path::new("src/extra.rs")),
            "{name} lib.rs keeps the parent gate"
        );
        let _ = fs::remove_dir_all(root);
    }
    Ok(())
}

/// #22726: `cargo test` builds a package with its default features, so a gate
/// they switch on is open. Any other feature, and a negation, stay a gate.
#[test]
fn a_gate_the_default_features_switch_on_is_open() -> Result<(), String> {
    const MANIFEST: &str = "[package]\nname = \"gate22726\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\ndefault = [\"std\"]\nstd = [\"text\"]\ntext = []\nextra = []\n";
    for (name, gate, refused) in [
        ("listed", "feature = \"std\"", false),
        ("implied", "feature = \"text\"", false),
        (
            "either",
            "any(feature = \"extra\", feature = \"text\")",
            false,
        ),
        ("other", "feature = \"extra\"", true),
        ("both", "all(feature = \"extra\", feature = \"text\")", true),
        ("negated", "not(feature = \"text\")", true),
    ] {
        let lib = format!("#[cfg({gate})]\npub mod merge;\n");
        let root = temp_crate(
            &format!("default-{name}"),
            &[
                ("Cargo.toml", MANIFEST),
                ("src/lib.rs", lib.as_str()),
                ("src/merge.rs", "mod parts;\n"),
                ("src/merge/parts.rs", "pub fn f(n: u8) -> bool { n > 5 }\n"),
            ],
        )?;
        assert_eq!(
            owner_gated_by_parent_mod_declarations(&root, Path::new("src/merge/parts.rs")),
            refused,
            "{gate}"
        );
        let _ = fs::remove_dir_all(root);
    }
    Ok(())
}
