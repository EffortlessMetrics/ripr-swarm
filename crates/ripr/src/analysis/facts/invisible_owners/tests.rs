#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::*;

fn record(source: &str) -> Option<FileText> {
    file_text(source)
}

#[test]
fn counts_out_of_line_declarations_and_path_literals() -> Result<(), String> {
    let text = record(
        "#[cfg(kani)] mod proofs; mod helpers;\n// mod proofs;\nconst S: &str = \"mod proofs;\";\nmod inline { mod proofs; }\n#[path = \"dir/proofs.rs\"]\nmod renamed;\n",
    )
    .ok_or("plain declarations are accountable")?;
    assert_eq!(text.out_of_line_modules.get("proofs"), Some(&2));
    assert_eq!(text.out_of_line_modules.get("helpers"), Some(&1));
    assert_eq!(text.out_of_line_modules.get("renamed"), Some(&1));
    assert_eq!(text.out_of_line_modules.get("inline"), None);
    assert_eq!(text.path_file_names.get("proofs.rs"), Some(&1));
    Ok(())
}

#[test]
fn unaccountable_shapes_fail_closed() {
    assert!(record("macro_rules! m { ($n:ident) => { mod $n; } }\n").is_none());
    assert!(record("#[cfg_attr(kani, path = \"proofs.rs\")]\nmod proofs;\n").is_none());
    assert!(record("#[path = concat!(\"a\", \".rs\")]\nmod proofs;\n").is_none());
    assert!(record("fn module_path() {}\nlet path = 1;\n").is_some());
    assert!(
        record("fn f(p: &str) -> String { format!(\"{path}\", path = p) }\n").is_some(),
        "a named format argument is not a cfg_attr path"
    );
}

#[test]
fn hidden_entries_are_reached_by_location_and_literal() -> Result<(), String> {
    let hidden = vec![
        (PathBuf::from("p/src/app"), "fixtures".to_string()),
        (PathBuf::from("p/src"), "alias".to_string()),
    ];
    let reaches = |file: &str, source: &str| -> Result<bool, String> {
        let text = record(source).ok_or("fixture text is accountable")?;
        // Refused, or not followable: no capture is offered here.
        Ok(reaches_hidden_entry(Path::new("p"), Path::new(file), &text, None, &hidden).is_none())
    };
    // `mod <name>` reaches a hidden entry at or below the file's directory.
    assert!(reaches("p/src/lib.rs", "mod alias;\n")?);
    assert!(reaches("p/src/lib.rs", "mod a { mod fixtures; }\n")?);
    assert!(reaches("p/src/app/mod.rs", "pub mod r#fixtures;\n")?);
    // A same-named module elsewhere resolves away from the hidden entry.
    assert!(!reaches("p/src/other/mod.rs", "mod fixtures;\n")?);
    assert!(!reaches("p/src/lib.rs", "mod helpers;\n")?);
    // `#[path]` literals: a hidden component, a non-`.rs` target, an
    // absolute path or one leaving the package all refuse.
    assert!(reaches(
        "p/tests/t.rs",
        "#[path = \"../src/app/fixtures/x.rs\"]\nmod x;\n"
    )?);
    assert!(reaches(
        "p/src/lib.rs",
        "#[path = \"inner\"]\nmod inner { mod x; }\n"
    )?);
    assert!(reaches(
        "p/src/lib.rs",
        "#[path = \"/etc/x.rs\"]\nmod x;\n"
    )?);
    assert!(reaches(
        "p/src/lib.rs",
        "#[path = \"../../q/x.rs\"]\nmod x;\n"
    )?);
    assert!(!reaches(
        "p/src/lib.rs",
        "#[path = \"inner/x.rs\"]\nmod x;\n"
    )?);
    // `..` after a hidden component folds lexically but resolves through
    // the link: refused even when captured.
    let source = "#[path = \"alias/../app/x.rs\"]\nmod x;\n";
    let text = record(source).ok_or("fixture text is accountable")?;
    let captured = ["alias/../app/x.rs".to_string()];
    assert_eq!(
        reaches_hidden_entry(
            Path::new("p"),
            Path::new("p/src/lib.rs"),
            &text,
            Some(&captured),
            &hidden,
        ),
        None
    );
    assert!(has_include_macro("include!(\"y.rs\");\n"));
    assert!(has_include_macro("core::include ! (\"y.rs\");\n"));
    assert!(!has_include_macro(
        "let s = include_str!(\"y.txt\"); // include!(x)\n"
    ));
    // A captured literal into a hidden directory resolves exactly and is
    // handed to the leaf check instead of refusing.
    let source = "#[path = \"../src/app/fixtures/x.rs\"]\nmod x;\n";
    let text = record(source).ok_or("fixture text is accountable")?;
    let captured = ["../src/app/fixtures/x.rs".to_string()];
    assert_eq!(
        reaches_hidden_entry(
            Path::new("p"),
            Path::new("p/tests/t.rs"),
            &text,
            Some(&captured),
            &hidden,
        ),
        Some(vec![PathBuf::from("p/src/app/fixtures/x.rs")])
    );
    Ok(())
}

/// A `..` with no named segment to cancel refuses (fail closed) instead of
/// dropping a leading `..` (#19173).
#[test]
fn normalize_relative_refuses_a_leading_parent_chain() {
    assert_eq!(normalize_relative(Path::new("../..")), None);
    assert_eq!(normalize_relative(Path::new("a/../..")), None);
    assert_eq!(
        normalize_relative(Path::new("a/../b")),
        Some(PathBuf::from("b"))
    );
}
