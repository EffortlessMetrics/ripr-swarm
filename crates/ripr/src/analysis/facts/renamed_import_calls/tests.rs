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
