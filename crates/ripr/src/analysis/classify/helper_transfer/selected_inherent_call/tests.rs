#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::helper_transfer"))]
use super::*;
use crate::analysis::facts::OwnedRustIndex;
use std::path::Path;

const SOURCE: &str = "struct Config { errors: Vec<String> }\nfn collect(flag: bool) -> Vec<String> { Vec::new() }\nimpl Config { fn parse(flag: bool) -> Self { let errors = collect(flag); Self { errors } } }\nfn sibling() { let ignored = collect(false); }\n#[test]\nfn direct_test() { let ignored = collect(false); }\n#[test]\nfn observes() { let malformed = Config::parse(true); check(&malformed); }\nfn check(config: &Config) { if config.errors.len() != 0 { std::process::abort(); } }\n";

fn index(source: &str) -> Result<RustIndex, String> {
    let facts =
        crate::analysis::syntax::ra::summarize_file_with_parser(Path::new("src/lib.rs"), source)?;
    Ok(RustIndex::from_owned(OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        files: [(PathBuf::from("src/lib.rs"), facts)].into_iter().collect(),
        ..Default::default()
    }))
}

fn receipts(source: &str) -> Result<Vec<SelectedInherentCall>, String> {
    let index = index(source)?;
    let helper = index
        .functions()
        .iter()
        .find(|function| function.name == "collect")
        .ok_or("missing helper")?;
    Ok(selected_inherent_calls(helper, &index, true))
}

#[test]
fn binds_exact_test_call_and_receiver_despite_multiple_helper_callers() -> Result<(), String> {
    let index = index(SOURCE)?;
    let helper = index
        .functions()
        .iter()
        .find(|function| function.name == "collect")
        .ok_or("missing helper")?;
    let chain = super::super::resolve_chain("collect", &index, true, &[]);
    assert!(
        chain.hops.is_empty(),
        "singleton resolver must still refuse multiple callers"
    );
    let proofs = selected_inherent_calls(helper, &index, true);
    assert_eq!(proofs.len(), 1);
    let proof = &proofs[0];
    assert_eq!(proof.test_name, "observes");
    assert_eq!(proof.callee.0, "src/lib.rs::impl Config::parse");
    assert_eq!(proof.helper.0, "src/lib.rs::collect");
    assert_eq!(
        &SOURCE[proof.call_expression.start..proof.call_expression.end],
        "Config::parse(true)"
    );
    assert_eq!(
        &SOURCE[proof.receiver_declaration.start..proof.receiver_declaration.end],
        "struct Config { errors: Vec<String> }"
    );
    assert!(
        SOURCE[proof.test_declaration.start..proof.test_declaration.end]
            .starts_with("#[test]\nfn observes()")
    );
    assert_eq!(
        &SOURCE[proof.helper_call_expression.start..proof.helper_call_expression.end],
        "collect(flag)"
    );
    assert!(selected_inherent_calls(helper, &index, false).is_empty());
    Ok(())
}

#[test]
fn refuses_trivia_equivalent_duplicate_selected_calls() -> Result<(), String> {
    for duplicate in [
        "Config :: parse(false)",
        "Config /* receiver */ :: /* method */ parse(false)",
        "Config\n::parse(false)",
        "Config::r#parse(false)",
        "r#Config::parse(false)",
        "self::Config::parse(false)",
        "crate::Config::parse(false)",
        "(Config::parse)(false)",
        "Config::parse",
        "<Config>::parse(false)",
    ] {
        let source = SOURCE.replace(
            "let malformed = Config::parse(true);",
            &format!("let malformed = Config::parse(true); let again = {duplicate};"),
        );
        assert!(receipts(&source)?.is_empty(), "duplicate {duplicate}");
    }
    Ok(())
}

#[test]
fn refuses_equivalent_duplicate_helper_references() -> Result<(), String> {
    for duplicate in [
        "r#collect(false)",
        "self::collect(false)",
        "crate::collect(false)",
        "(collect)(false)",
        "collect",
    ] {
        let source = SOURCE.replace(
            "let errors = collect(flag);",
            &format!("let errors = collect(flag); let again = {duplicate};"),
        );
        assert!(receipts(&source)?.is_empty(), "duplicate {duplicate}");
    }
    Ok(())
}

#[test]
fn refuses_parent_reexport_competing_helper_reference() -> Result<(), String> {
    for (export, reference) in [
        ("collect", "super::collect(false)"),
        ("collect as alias", "super::alias(false)"),
    ] {
        let parent = format!("mod child; pub(crate) use child::{export};");
        let child = SOURCE
            .replace("fn collect", "pub(crate) fn collect")
            .replace(
                "let errors = collect(flag);",
                &format!("let other = {reference}; let errors = collect(flag);"),
            );
        let mut facts = Vec::new();
        for (path, source) in [
            ("src/lib.rs", parent.as_str()),
            ("src/child.rs", child.as_str()),
        ] {
            facts.push((
                PathBuf::from(path),
                crate::analysis::syntax::ra::summarize_file_with_parser(Path::new(path), source)?,
            ));
        }
        let index = RustIndex::from_owned(OwnedRustIndex {
            functions: facts
                .iter()
                .flat_map(|(_, file)| file.functions.clone())
                .collect(),
            tests: facts
                .iter()
                .flat_map(|(_, file)| file.tests.clone())
                .collect(),
            files: facts.into_iter().collect(),
            ..Default::default()
        });
        let helper = index
            .functions()
            .iter()
            .find(|function| function.name == "collect")
            .ok_or("missing helper")?;
        assert!(selected_inherent_calls(helper, &index, true).is_empty());
    }
    Ok(())
}

#[test]
fn binds_unique_calls_with_path_trivia() -> Result<(), String> {
    for spelling in [
        "Config :: parse(true)",
        "Config /* receiver */ :: /* method */ parse(true)",
        "Config\n::parse(true)",
    ] {
        let source = SOURCE.replace("Config::parse(true)", spelling);
        assert_eq!(receipts(&source)?.len(), 1, "unique {spelling}");
    }
    Ok(())
}

#[test]
fn refuses_unresolved_competing_qualifications_but_retains_distinct_root_receiver()
-> Result<(), String> {
    for duplicate in [
        "super::Config::parse(false)",
        "foreign::parse(false)",
        "crate::parent::Config::parse(false)",
    ] {
        let source = SOURCE.replace(
            "let malformed = Config::parse(true);",
            &format!("let other = {duplicate}; let malformed = Config::parse(true);"),
        );
        assert!(receipts(&source)?.is_empty(), "unresolved {duplicate}");
    }
    let source = format!(
        "struct Other; impl Other {{ fn parse(flag: bool) -> Self {{ Self }} }}\n{}",
        SOURCE.replace(
            "let malformed = Config::parse(true);",
            "let other = Other::parse(false); let malformed = Config::parse(true);"
        )
    );
    assert_eq!(
        receipts(&source)?.len(),
        1,
        "distinct nominal receiver must remain noncompeting"
    );
    Ok(())
}

#[test]
fn distinct_receiver_requires_an_inherent_function_member() -> Result<(), String> {
    for declaration in [
        "impl Other { const parse: fn(bool) -> Config = Config::parse; }",
        "impl Other { const parse: fn(bool) -> Config = Config::parse as fn(bool) -> Config; }",
        "impl Other { const parse: fn(bool) -> Config = crate::Config::parse; }",
        "impl Other { const parse: fn(bool) -> Config = (Config::parse); }",
        "impl Other { const parse: &'static fn(bool) -> Config = &(Config::parse as fn(bool) -> Config); }",
        "fn noop(_: bool) -> Config { Config { errors: Vec::new() } } impl Other { const parse: fn(bool) -> Config = noop; }",
        "trait Callable { const parse: fn(bool) -> Config; } impl Callable for Other { const parse: fn(bool) -> Config = Config::parse; }",
    ] {
        let source = format!(
            "struct Other; {declaration}\n{}",
            SOURCE.replace(
                "let malformed",
                "let other = Other::parse(false); let malformed"
            )
        );
        assert!(
            receipts(&source)?.is_empty(),
            "unresolved callable {declaration}"
        );
    }
    // A distinct function may invoke the selected function internally.
    // This binds direct declarations, not a number of runtime invocations.
    let source = format!(
        "struct Other; impl Other {{ fn parse(flag: bool) -> Config {{ Config::parse(flag) }} }}\n{}",
        SOURCE.replace(
            "let malformed",
            "let other = Other::parse(false); let malformed"
        )
    );
    assert_eq!(receipts(&source)?.len(), 1);
    Ok(())
}

#[test]
fn refuses_unknown_callable_references_regardless_of_name() -> Result<(), String> {
    for (declaration, call) in [
        (
            "struct Other; impl Other { const alias: fn(bool) -> Config = Config::parse; }",
            "Other::alias(false)",
        ),
        (
            "struct Other; trait Callable { const alias: fn(bool) -> Config; } impl Callable for Other { const alias: fn(bool) -> Config = Config::parse; }",
            "Other::alias(false)",
        ),
        (
            "const ALIAS: fn(bool) -> Config = Config::parse;",
            "ALIAS(false)",
        ),
    ] {
        let source = format!(
            "{declaration}\n{}",
            SOURCE.replace(
                "let malformed",
                &format!("let other = {call}; let malformed")
            )
        );
        assert!(receipts(&source)?.is_empty(), "unknown {call}");
    }
    let original_observer = SOURCE.replace(
        "check(&malformed);",
        "if malformed.errors.len() != 0 { std::process::abort(); }",
    );
    assert!(
        receipts(&original_observer)?.is_empty(),
        "original opaque observer scope"
    );
    let opaque_call = SOURCE.replace("check(&malformed);", "if false { std::process::abort(); }");
    assert!(
        receipts(&opaque_call)?.is_empty(),
        "opaque call independently of method syntax"
    );
    for call in ["std::process::abort()", "malformed.errors.len()"] {
        let source = SOURCE.replace("check(&malformed);", &format!("let ignored = {call};"));
        assert!(receipts(&source)?.is_empty(), "opaque {call}");
    }
    Ok(())
}

#[test]
fn refuses_unsupported_unique_path_spellings() -> Result<(), String> {
    for spelling in [
        "Config::r#parse(true)",
        "self::Config::parse(true)",
        "crate::Config::parse(true)",
        "::Config::parse(true)",
        "Config::parse::<bool>(true)",
        "(Config::parse)(true)",
        "<Config>::parse(true)",
    ] {
        let source = SOURCE.replace("Config::parse(true)", spelling);
        assert!(receipts(&source)?.is_empty(), "unsupported {spelling}");
    }
    Ok(())
}

#[test]
fn refuses_ambiguous_or_unresolved_declaration_and_call_shapes() -> Result<(), String> {
    for (label, source) in [
        (
            "wrong qualification",
            SOURCE.replace("Config::parse(true)", "Other::parse(true)"),
        ),
        (
            "alias",
            format!(
                "type Other = Config;\n{}",
                SOURCE.replace("Config::parse(true)", "Other::parse(true)")
            ),
        ),
        (
            "competing alias call",
            format!(
                "type Alias = Config;\n{}",
                SOURCE.replace(
                    "let malformed",
                    "let again = Alias::parse(false); let malformed"
                )
            ),
        ),
        (
            "shadowed type",
            SOURCE.replace("let malformed", "struct Config; let malformed"),
        ),
        (
            "local import",
            SOURCE.replace("let malformed", "use foreign::Config; let malformed"),
        ),
        ("glob", format!("use foreign::*;\n{SOURCE}")),
        ("super glob", format!("use super::*;\n{SOURCE}")),
        (
            "async function",
            SOURCE.replace("fn parse", "async fn parse"),
        ),
        (
            "async block",
            SOURCE.replace(
                "let malformed = Config::parse(true);",
                "let future = async { Config::parse(true) };",
            ),
        ),
        (
            "closure",
            SOURCE.replace("Config::parse(true)", "(|| Config::parse(true))()"),
        ),
        (
            "multiple calls",
            SOURCE.replace(
                "let malformed",
                "let other = Config::parse(false); let malformed",
            ),
        ),
        (
            "nested call",
            SOURCE.replace("Config::parse(true)", "other(Config::parse(true))"),
        ),
        (
            "trait impl",
            SOURCE.replace("impl Config", "impl Trait for Config"),
        ),
        (
            "generic impl",
            SOURCE.replace("impl Config", "impl<T> Config"),
        ),
        (
            "generic method",
            SOURCE.replace("fn parse(", "fn parse<T>("),
        ),
        (
            "generic type",
            SOURCE.replace("struct Config {", "struct Config<T> {"),
        ),
        (
            "cfg method",
            SOURCE.replace("fn parse", "#[cfg(feature = \"x\")] fn parse"),
        ),
        (
            "proc attr",
            SOURCE.replace("struct Config", "#[rewrite] struct Config"),
        ),
        ("item macro", format!("define_config!();\n{SOURCE}")),
        (
            "statement macro",
            SOURCE.replace("let malformed", "assert!(true); let malformed"),
        ),
        ("extern import", format!("extern crate external;\n{SOURCE}")),
        (
            "type namespace competitor",
            format!("mod nested {{ enum Config {{ A }} }}\n{SOURCE}"),
        ),
        (
            "evidence helper",
            SOURCE.replace("fn collect", "#[test]\nfn collect"),
        ),
        (
            "discard binding",
            SOURCE.replace(
                "let malformed = Config::parse(true);",
                "let _ = Config::parse(true);",
            ),
        ),
        (
            "multiple helper calls",
            SOURCE.replace(
                "let errors = collect(flag);",
                "let before = collect(false); let errors = collect(flag);",
            ),
        ),
        (
            "shadowed helper",
            SOURCE.replace("let errors", "let collect = |_| Vec::new(); let errors"),
        ),
        (
            "ignored qualified call",
            SOURCE.replace(
                "let malformed = Config::parse(true);",
                "Config::parse(true);",
            ),
        ),
    ] {
        assert!(receipts(&source)?.is_empty(), "accepted {label}");
    }
    Ok(())
}

#[test]
fn retains_separate_test_identities_and_refuses_two_eligible_paths() -> Result<(), String> {
    let two_tests =
        format!("{SOURCE}\n#[test]\nfn another() {{ let other = Config::parse(false); }}\n");
    let proofs = receipts(&two_tests)?;
    assert_eq!(proofs.len(), 2);
    assert_ne!(proofs[0].test_declaration, proofs[1].test_declaration);
    assert_ne!(proofs[0].call_expression, proofs[1].call_expression);
    let two_paths = SOURCE.replace(
        "let malformed = Config::parse(true);",
        "let first = Config::parse(true); let second = Alternate::parse(true);",
    );
    let two_paths = format!(
        "struct Alternate;\nimpl Alternate {{ fn parse(flag: bool) -> Self {{ let errors = collect(flag); Self }} }}\n{two_paths}"
    );
    assert!(receipts(&two_paths)?.is_empty());
    Ok(())
}

#[test]
fn question_mark_retains_only_the_exact_call_identity() -> Result<(), String> {
    let source = SOURCE
        .replace(
            "fn parse(flag: bool) -> Self",
            "fn parse(flag: bool) -> Result<Self, ()>",
        )
        .replace("Self { errors }", "wrap(errors)")
        .replace("fn observes() {", "fn observes() -> Result<(), ()> {")
        .replace("Config::parse(true);", "Config::parse(true)?;")
        .replace("check(&malformed); }", "check(&malformed); success() }");
    let source = format!(
        "{source}\nfn wrap(errors: Vec<String>) -> Result<Config, ()> {{ Ok(Config {{ errors }}) }}\nfn success() -> Result<(), ()> {{ Ok(()) }}\n"
    );
    let proofs = receipts(&source)?;
    assert_eq!(proofs.len(), 1);
    assert_eq!(
        &source[proofs[0].call_expression.start..proofs[0].call_expression.end],
        "Config::parse(true)"
    );
    Ok(())
}
