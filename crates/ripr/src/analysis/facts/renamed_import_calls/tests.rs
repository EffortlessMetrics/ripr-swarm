use crate::analysis::facts::build_index;
use std::error::Error;
use std::path::PathBuf;

fn call_names_by_line(source: &str) -> Result<Vec<(usize, String)>, Box<dyn Error>> {
    let root = std::env::temp_dir().join(format!(
        "ripr-renamed-import-calls-{}",
        crate::testing::unique_temp_suffix()
    ));
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='t'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    std::fs::write(root.join("src/lib.rs"), source)?;
    let index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    let calls = index
        .tests()
        .iter()
        .flat_map(|test| test.calls.iter().map(|call| (call.line, call.name.clone())))
        .collect();
    let _ = std::fs::remove_dir_all(&root);
    Ok(calls)
}

const HEADER: &str = "mod pricing {\n    pub fn owner(x: i32) -> i32 {\n        x\n    }\n}\n#[cfg(test)]\nmod tests {\n    use crate::pricing::owner as dt;\n    struct H;\n    impl H {\n        fn dt(&self, x: i32) -> i32 {\n            x\n        }\n    }\n    #[test]\n    fn t() {\n";

#[test]
fn a_method_call_fact_is_not_renamed_to_the_owner() -> Result<(), Box<dyn Error>> {
    let source = format!(
        "{HEADER}        let helper = H;\n        assert_eq!(helper.dt(5), 5);\n        assert_eq!(dt(100), 100);\n    }}\n}}\n"
    );
    let calls = call_names_by_line(&source)?;
    let on = |line: usize| -> Vec<&str> {
        calls
            .iter()
            .filter(|(at, _)| *at == line)
            .map(|(_, name)| name.as_str())
            .collect()
    };
    // Line 18 holds `helper.dt(5)`, line 19 the real alias call.
    assert!(on(18).contains(&"dt"), "{calls:?}");
    assert!(!on(18).contains(&"owner"), "{calls:?}");
    assert!(on(19).contains(&"owner"), "{calls:?}");
    assert!(!on(19).contains(&"dt"), "{calls:?}");
    Ok(())
}

#[test]
fn a_path_or_declaration_named_like_the_alias_is_not_renamed() -> Result<(), Box<dyn Error>> {
    let source = format!(
        "{HEADER}        assert_eq!(H.dt(5), 5);\n        assert_eq!(dt(100), 100);\n        assert_eq!(self::dt(1), 1);\n    }}\n}}\n"
    );
    let calls = call_names_by_line(&source)?;
    // `H.dt(5)` (17) and `self::dt(1)` (19) are not the alias; line 18 is.
    let owner_at = |at: usize| {
        calls
            .iter()
            .any(|(line, name)| *line == at && name == "owner")
    };
    assert!(!owner_at(17), "{calls:?}");
    assert!(owner_at(18), "{calls:?}");
    assert!(!owner_at(19), "{calls:?}");
    Ok(())
}

/// #13754: name scopes kept by a long-lived server equal the fresh reading,
/// are read once per text and test position, and are read again when the
/// text or the position differs.
#[test]
fn kept_name_scopes_equal_a_fresh_reading_and_follow_the_text() -> Result<(), Box<dyn Error>> {
    use super::{KeptScopes, ScopeMemo};
    use std::cell::Cell;

    let source = format!(
        "{HEADER}        assert_eq!(dt(100), 100);\n    }}\n    #[test]\n    fn u() {{\n        let dt = |x: i32| x;\n        assert_eq!(dt(1), 1);\n    }}\n}}\n"
    );
    let root = std::env::temp_dir().join(format!(
        "ripr-renamed-import-scopes-{}",
        crate::testing::unique_temp_suffix()
    ));
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='t'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    std::fs::write(root.join("src/lib.rs"), &source)?;
    let index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    let _ = std::fs::remove_dir_all(&root);
    let tests = index.tests();
    assert_eq!(tests.len(), 2, "fixture premise: two tests");

    let memo = ScopeMemo::default();
    let reads = Cell::new(0);
    let fresh = |test: &crate::analysis::facts::TestFact| {
        index
            .source_syntax
            .get(&index, &test.file)
            .and_then(|snapshot| snapshot.name_scopes(test))
    };
    // Each lookup starts a new file visit, as each index build does.
    let asked = |memo: Option<&ScopeMemo>, text: &str, test: &crate::analysis::facts::TestFact| {
        KeptScopes::of(memo, text).name_scopes(test, || {
            reads.set(reads.get() + 1);
            fresh(test)
        })
    };
    let kept = |text: &str, test: &crate::analysis::facts::TestFact| asked(Some(&memo), text, test);
    let mut seen = Vec::new();
    for _ in 0..2 {
        for test in tests {
            let scopes = kept(&source, test);
            assert_eq!(scopes, fresh(test), "{}", test.name);
            assert!(
                scopes.is_some(),
                "fixture premise: {} has scopes",
                test.name
            );
            seen.push(scopes);
        }
    }
    assert_eq!(reads.get(), 2, "one reading per test");
    assert_ne!(
        seen[0], seen[1],
        "fixture premise: the two tests differ in scopes"
    );
    // One visit serves all of a file's tests.
    let mut visit = KeptScopes::of(Some(&memo), &source);
    for (test, earlier) in tests.iter().zip(&seen) {
        let scopes = visit.name_scopes(test, || {
            reads.set(reads.get() + 1);
            fresh(test)
        });
        assert_eq!(&scopes, earlier);
    }
    assert_eq!(reads.get(), 2);

    // Each part of the position is its own question: a test differing in
    // name, first line or last line alone is read, never answered by its
    // neighbour.
    let mut expected = 2;
    for part in 0..3 {
        let mut other = tests[0].clone();
        match part {
            0 => other.name.push('x'),
            1 => other.start_line += 1,
            _ => other.end_line += 1,
        }
        for _ in 0..2 {
            let _ = kept(&source, &other);
        }
        expected += 1;
        assert_eq!(reads.get(), expected, "part {part} is in the key");
    }
    // A generated test is outside the key and always reads.
    let mut generated = tests[0].clone();
    generated.generated = Some(crate::analysis::facts::MacroGeneratedOrigin {
        body_declares_items: false,
    });
    for _ in 0..2 {
        let _ = kept(&source, &generated);
    }
    expected += 2;
    assert_eq!(reads.get(), expected);
    // Any other text is read, even for the same test.
    let _ = kept(&format!("{source}\n"), &tests[0]);
    expected += 1;
    assert_eq!(reads.get(), expected);
    // Without a memo every lookup reads.
    for _ in 0..2 {
        assert_eq!(asked(None, &source, &tests[0]), seen[0]);
    }
    assert_eq!(reads.get(), expected + 2);
    Ok(())
}

/// #13754: the pass itself asks the memo under the text of the file whose
/// tests it visits and keeps an answer there. The index is already written,
/// so the passes here change nothing in it with or without a memo.
#[test]
fn the_pass_keeps_scopes_under_the_visited_file_text() -> Result<(), Box<dyn Error>> {
    use super::{ScopeMemo, normalize_renamed_import_calls_through};

    let source = format!("{HEADER}        assert_eq!(dt(100), 100);\n    }}\n}}\n");
    let root = std::env::temp_dir().join(format!(
        "ripr-renamed-import-pass-{}",
        crate::testing::unique_temp_suffix()
    ));
    std::fs::create_dir_all(root.join("src"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='t'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    std::fs::write(root.join("src/lib.rs"), &source)?;
    let mut index = build_index(&root, &[PathBuf::from("src/lib.rs")])?;
    let _ = std::fs::remove_dir_all(&root);
    let calls = |index: &crate::analysis::facts::RustIndex| -> Vec<(usize, String)> {
        index
            .tests()
            .iter()
            .flat_map(|test| test.calls.iter().map(|call| (call.line, call.name.clone())))
            .collect()
    };
    let built = calls(&index);
    assert!(
        built.iter().any(|(_, name)| name == "owner"),
        "fixture premise: the build wrote the alias call: {built:?}"
    );

    let memo = ScopeMemo::default();
    assert_eq!(memo.held().0, 0);
    for _ in 0..2 {
        normalize_renamed_import_calls_through(&mut index, Some(&memo))?;
        assert_eq!(calls(&index), built);
        assert_eq!(memo.held().0, 1, "one visited file renames an import");
        assert!(
            memo.held().1 > source.len(),
            "an answer is kept beside the text"
        );
    }
    // The remembered text is the file's own: asking for it adds nothing.
    assert!(memo.text(&source).is_some());
    assert_eq!(memo.held().0, 1);
    normalize_renamed_import_calls_through(&mut index, None)?;
    assert_eq!(calls(&index), built);
    Ok(())
}
