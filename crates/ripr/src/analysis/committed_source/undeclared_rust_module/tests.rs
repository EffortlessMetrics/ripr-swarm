use super::*;

fn tree(files: &[(&str, &str)]) -> Result<tempfile::TempDir, String> {
    let dir = tempfile::tempdir().map_err(|err| format!("temp dir: {err}"))?;
    for (path, body) in files {
        let path = dir.path().join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("create dir: {err}"))?;
        }
        std::fs::write(&path, body).map_err(|err| format!("write file: {err}"))?;
    }
    Ok(dir)
}

#[test]
fn a_rust_file_its_crate_root_never_names_is_undeclared() -> Result<(), String> {
    let dir = tree(&[
        ("src/lib.rs", "pub mod kept;\nmod net;\npub fn model() {}\n"),
        ("src/kept.rs", ""),
        ("src/gen.rs", ""),
        ("src/net.rs", "mod wire;\n"),
        ("src/net/wire.rs", ""),
        ("src/net/stray.rs", ""),
        ("src/old/mod.rs", ""),
    ])?;
    let root = dir.path();
    for undeclared in ["src/gen.rs", "src/net/stray.rs", "src/old/mod.rs"] {
        assert!(
            is_undeclared_rust_module(root, undeclared),
            "{undeclared} is declared nowhere"
        );
    }
    for declared in ["src/kept.rs", "src/net/wire.rs", "src/net.rs"] {
        assert!(
            !is_undeclared_rust_module(root, declared),
            "{declared} is declared by its parent"
        );
    }
    Ok(())
}

#[test]
fn every_way_a_parent_can_name_the_file_keeps_it() -> Result<(), String> {
    for parent in [
        "mod gen;\n",
        "pub(crate) mod gen;\n",
        "#[cfg(feature = \"x\")]\nmod gen {\n}\n",
        "mod r#gen;\n",
        "#[path = \"gen.rs\"]\nmod generated;\n",
        "include!(\"gen.rs\");\n",
        "include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));\n",
        "// mod gen;\n",
    ] {
        let dir = tree(&[("src/lib.rs", parent), ("src/gen.rs", "")])?;
        assert!(
            !is_undeclared_rust_module(dir.path(), "src/gen.rs"),
            "parent text {parent:?} names the file"
        );
    }
    // Near misses name another module.
    for parent in [
        "mod generic;\n",
        "mod regen;\n",
        "fn modgen() {}\n",
        "model gen\n",
    ] {
        let dir = tree(&[("src/lib.rs", parent), ("src/gen.rs", "")])?;
        assert!(
            is_undeclared_rust_module(dir.path(), "src/gen.rs"),
            "parent text {parent:?} does not name the file"
        );
    }
    Ok(())
}

#[test]
fn a_file_that_cannot_be_placed_stays_disclosed() -> Result<(), String> {
    let dir = tree(&[
        ("src/lib.rs", ""),
        ("src/main.rs", ""),
        ("build.rs", ""),
        ("tests/it.rs", ""),
        ("examples/demo.rs", ""),
        ("src/bin/tool.rs", ""),
        ("gen/out.rs", ""),
        ("top.rs", ""),
        ("src/notes.py", ""),
    ])?;
    for path in [
        "src/lib.rs",
        "src/main.rs",
        "build.rs",
        "tests/it.rs",
        "examples/demo.rs",
        "src/bin/tool.rs",
        // No parent module file exists beside it.
        "gen/out.rs",
        "top.rs",
        "src/notes.py",
    ] {
        assert!(
            !is_undeclared_rust_module(dir.path(), path),
            "{path} must stay disclosed"
        );
    }
    Ok(())
}

#[test]
fn a_neighbor_that_names_the_file_in_a_string_keeps_it() -> Result<(), String> {
    // A sibling module includes it; the crate root never mentions it.
    let dir = tree(&[
        ("src/lib.rs", "mod proto;\n"),
        ("src/proto.rs", "include!(\"gen.rs\");\n"),
        ("src/gen.rs", ""),
        ("src/stray.rs", ""),
    ])?;
    assert!(!is_undeclared_rust_module(dir.path(), "src/gen.rs"));
    assert!(is_undeclared_rust_module(dir.path(), "src/stray.rs"));

    // A module one level up reaches it with `#[path]`.
    let dir = tree(&[
        ("src/lib.rs", "mod net;\n"),
        ("src/net.rs", "mod wire;\n"),
        ("src/net/wire.rs", ""),
        ("src/net/x.rs", ""),
        ("src/net/y.rs", ""),
        ("src/other.rs", "#[path = \"net/x.rs\"]\nmod x;\n"),
    ])?;
    assert!(!is_undeclared_rust_module(dir.path(), "src/net/x.rs"));
    assert!(is_undeclared_rust_module(dir.path(), "src/net/y.rs"));

    // A file's own text does not name it.
    let dir = tree(&[
        ("src/lib.rs", ""),
        ("src/gen.rs", "// regenerate with tool --out \"gen.rs\"\n"),
    ])?;
    assert!(is_undeclared_rust_module(dir.path(), "src/gen.rs"));
    Ok(())
}

#[test]
fn an_oversized_or_crowded_neighborhood_keeps_the_file() -> Result<(), String> {
    let big = "x".repeat(usize::try_from(MAX_PARENT_BYTES).map_err(|err| err.to_string())? + 1);
    let dir = tree(&[("src/lib.rs", ""), ("src/big.rs", &big), ("src/gen.rs", "")])?;
    assert!(!is_undeclared_rust_module(dir.path(), "src/gen.rs"));

    let dir = tree(&[("src/lib.rs", ""), ("src/gen.rs", "")])?;
    for index in 0..=MAX_NEIGHBOR_FILES {
        std::fs::write(dir.path().join(format!("src/m{index}.rs")), "")
            .map_err(|err| format!("write file: {err}"))?;
    }
    assert!(!is_undeclared_rust_module(dir.path(), "src/gen.rs"));
    Ok(())
}
