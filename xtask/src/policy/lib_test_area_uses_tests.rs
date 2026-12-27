use super::super::lib_test_areas::{area_findings, gate_line};
use super::*;

const PY: &str = "analysis::language::python";

/// The violations of a Python tree: `helpers` is a gated test module, `user`
/// is an ungated one with `body`, and `extra` adds or replaces files.
fn violations(body: &str, extra: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let root = "analysis/language/python";
    let mut tree = BTreeMap::from([
        (
            "lib.rs".to_string(),
            "mod analysis;\nmod lsp;\n".to_string(),
        ),
        (
            "lsp.rs".to_string(),
            "#[cfg(test)]\nmod tests;\n".to_string(),
        ),
        ("lsp/tests.rs".to_string(), gate_line("lsp")),
        ("analysis/mod.rs".to_string(), "mod language;\n".to_string()),
        (
            "analysis/language.rs".to_string(),
            "mod python;\n".to_string(),
        ),
        (
            format!("{root}.rs"),
            "mod limits;\nmod guidance;\n#[cfg(test)]\nmod row_tests;\n".to_string(),
        ),
        (format!("{root}/row_tests.rs"), gate_line(PY)),
        (
            format!("{root}/limits.rs"),
            "#[cfg(test)]\nmod tests;\n".to_string(),
        ),
        (
            format!("{root}/limits/tests.rs"),
            format!("{}\npub fn owner() {{}}\n", gate_line(PY)),
        ),
        (
            format!("{root}/guidance.rs"),
            "#[cfg(test)]\nmod tests;\n".to_string(),
        ),
        (format!("{root}/guidance/tests.rs"), body.to_string()),
    ]);
    for (path, text) in extra {
        tree.insert((*path).to_string(), (*text).to_string());
    }
    Ok(area_findings(&tree, &BTreeSet::new())?.violations)
}

const USER: &str = "analysis/language/python/guidance/tests.rs";

#[test]
fn an_ungated_test_file_that_names_a_gated_one_is_refused() -> Result<(), String> {
    for body in [
        // #20172 and #19754: a call path and `use` paths.
        "fn t() { super::super::limits::tests::owner(); }",
        "use super::super::limits::tests::owner;",
        "use super::super::{row_tests, limits as l};",
        "use crate::analysis::language::python::limits::{self, tests::{owner}};",
        "use crate::analysis::language::python::row_tests::*;",
        // Tokens of a macro call, and a path one inline module deeper.
        "fn t() { assert_eq!(super::super::limits::tests::owner(), ()); }",
        "mod inner { fn t() { super::super::super::limits::tests::owner(); } }",
        "type T = Vec<super::super::row_tests::Row>;",
    ] {
        let found = violations(body, &[])?;
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        assert!(found[0].starts_with(&format!("crates/ripr/src/{USER} uses ")));
        assert!(found[0].contains(&format!("add `{}` as its first line", gate_line(PY))));
        // The gate the message asks for clears it.
        let gated = format!("{}\n{body}", gate_line(PY));
        assert_eq!(violations(&gated, &[])?, Vec::<String>::new(), "{body}");
    }
    Ok(())
}

#[test]
fn a_file_that_names_no_gated_module_stays_a_note() -> Result<(), String> {
    for body in [
        "use super::*;\nfn t() { limits(); tests(); }",
        "// super::super::limits::tests::owner()\nconst S: &str = \"super::super::row_tests::x\";",
        "use super::super::limits::production;",
        // The same names in a module of its own.
        "mod row_tests { pub fn x() {} }\nfn t() { row_tests::x(); self::row_tests::x(); }",
        "fn t(a: u8) { let row_tests: u8 = a; }",
        // An attribute on a gated module's declaration is outside the module.
        "#[cfg(test)]\n#[rustfmt::skip]\nmod more;",
    ] {
        let more = gate_line(PY);
        let extra = [(
            "analysis/language/python/guidance/tests/more.rs",
            more.as_str(),
        )];
        let extra = if body.contains("mod more") {
            &extra[..]
        } else {
            &[]
        };
        assert_eq!(violations(body, extra)?, Vec::<String>::new(), "{body}");
    }
    Ok(())
}

#[test]
fn a_parent_glob_brings_in_a_gated_sibling() -> Result<(), String> {
    let sibling = "analysis/language/python/other_tests.rs";
    let parent = "mod limits;\nmod guidance;\n#[cfg(test)]\nmod row_tests;\n#[cfg(test)]\nmod other_tests;\n";
    let find = |body: &str| {
        violations(
            "",
            &[("analysis/language/python.rs", parent), (sibling, body)],
        )
    };
    assert_eq!(find("use super::*;\nfn t() { row_tests::x(); }")?.len(), 1);
    assert_eq!(find("fn t() { row_tests::x(); }")?, Vec::<String>::new());
    // A leading `::` names an external crate, and a name after `<T>::` a type's.
    for body in [
        "use super::*;\nfn t() { ::row_tests::x(); assert!(::row_tests::x()); }",
        "use super::*;\nuse ::row_tests::x;",
        "use super::*;\nfn t() { <Row>::row_tests::x(); }",
    ] {
        assert_eq!(find(body)?, Vec::<String>::new(), "{body}");
    }
    assert_eq!(
        find("use super::*;\nmod row_tests { pub fn x() {} }\nfn t() { row_tests::x(); }")?,
        Vec::<String>::new()
    );
    Ok(())
}

/// Production code, and tests of another area, cannot take the gate: the
/// module they use has to be shared.
#[test]
fn a_user_outside_the_area_needs_a_shared_module() -> Result<(), String> {
    let path = "crate::analysis::language::python::limits::tests::owner();";
    let gated = format!("{}\nfn t() {{ {path} }}", gate_line("lsp"));
    let production = format!("#[cfg(test)]\nmod tests;\n#[cfg(test)]\nfn t() {{ {path} }}");
    for (file, text) in [("lsp/tests.rs", &gated), ("lsp.rs", &production)] {
        let found = violations("", &[(file, text)])?;
        assert_eq!(found.len(), 1, "{file}: {found:?}");
        assert!(found[0].contains(&format!("{file} uses ")), "{found:?}");
        assert!(found[0].contains(
            "list analysis/language/python/limits/tests.rs in policy/lib-test-area-shared.txt"
        ));
    }
    Ok(())
}

/// A module under a gated one is left out with it.
#[test]
fn a_child_of_a_gated_module_needs_no_gate() -> Result<(), String> {
    let parent = format!("{}\nmod child;", gate_line(PY));
    let child = "analysis/language/python/guidance/tests/child.rs";
    let body = "use crate::analysis::language::python::row_tests::x;";
    assert_eq!(violations(&parent, &[(child, body)])?, Vec::<String>::new());
    assert_eq!(violations("mod child;", &[(child, body)])?.len(), 1);
    Ok(())
}

/// `#[path]` decides which file a module name means.
#[test]
fn a_path_attribute_is_followed() -> Result<(), String> {
    let limits =
        "#[cfg(test)]\nmod tests;\n#[cfg(test)]\n#[path = \"limits_cases.rs\"]\nmod cases;\n";
    let cases = gate_line(PY);
    let extra = [
        ("analysis/language/python/limits.rs", limits),
        ("analysis/language/python/limits_cases.rs", cases.as_str()),
    ];
    let named = violations("use super::super::limits::cases::x;", &extra)?;
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(named[0].contains("python/limits_cases.rs"), "{named:?}");
    Ok(())
}
