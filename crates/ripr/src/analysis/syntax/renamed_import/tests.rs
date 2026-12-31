use super::{
    Alias, aliases_of_fn, may_call_by_name, names_after_as, rewrite_alias_calls,
    spells_a_renaming_import, unambiguous_aliases,
};
use crate::analysis::syntax::name_scope::name_scopes_for_fn;
use ra_ap_syntax::AstNode as _;

fn alias(bound: &str, path: &[&str]) -> Alias {
    Alias {
        bound: bound.to_string(),
        path: path.iter().map(|segment| segment.to_string()).collect(),
    }
}

fn dt() -> Vec<Alias> {
    vec![alias("dt", &["crate", "pricing", "owner"])]
}

fn rewritten(text: &str) -> String {
    rewrite_alias_calls(text, &dt())
}

const OWNER: &str = "crate::pricing::owner";

#[test]
fn a_bare_call_is_written_as_its_path() {
    assert_eq!(rewritten("dt(100)"), format!("{OWNER}(100)"));
    assert_eq!(
        rewritten("x = dt (1) + dt(2)"),
        format!("x = {OWNER} (1) + {OWNER}(2)")
    );
}

#[test]
fn a_call_that_is_not_the_bare_alias_is_unchanged() {
    for text in [
        "h.dt(1)",
        "h .dt(1)",
        "m::dt(1)",
        "Self::dt(1)",
        "dt!(1)",
        "dt::<u8>(1)",
        "my_dt(1)",
        "dt_2(1)",
        "\u{e9}dt(1)",
        "dt\u{e9}(1)",
        "let s = \"dt(1)\";",
        "// dt(1)",
        "/* dt(1) */",
        "r#dt(1)",
        "fn dt(x: i32) -> i32 { x }",
        "pub fn dt (x: i32) {}",
        "dt",
        "let f = dt;",
    ] {
        assert_eq!(rewritten(text), text, "{text}");
    }
}

#[test]
fn a_bare_call_beside_a_method_call_rewrites_only_the_bare_call() {
    assert_eq!(
        rewritten("dt(1); h.dt(2); m::dt(3)"),
        format!("{OWNER}(1); h.dt(2); m::dt(3)")
    );
}

#[test]
fn a_function_named_like_the_alias_is_not_a_fn_keyword_prefix() {
    // `refn dt(` is not the `fn` keyword.
    assert_eq!(rewritten("refn dt(1)"), format!("refn {OWNER}(1)"));
}

fn aliases_at(source: &str, line: usize, name: &str) -> Result<Vec<String>, String> {
    let scopes = name_scopes_for_fn(source, line, name).ok_or("function scopes")?;
    Ok(unambiguous_aliases(&scopes)
        .into_iter()
        .map(|alias| format!("{}={}", alias.bound, alias.path.join("::")))
        .collect())
}

#[test]
fn a_single_import_in_the_test_module_is_an_alias() -> Result<(), String> {
    let source = "mod tests {\n    use crate::pricing::owner as dt;\n    fn t() {\n        dt(1);\n    }\n}\n";
    assert_eq!(aliases_at(source, 3, "t")?, ["dt=crate::pricing::owner"]);
    Ok(())
}

#[test]
fn an_import_in_a_sibling_module_is_not_visible() -> Result<(), String> {
    let source = "mod other {\n    use crate::pricing::owner as dt;\n}\nmod tests {\n    fn t() {\n        dt(1);\n    }\n}\n";
    assert!(aliases_at(source, 5, "t")?.is_empty());
    Ok(())
}

#[test]
fn a_cfg_gated_import_is_not_an_alias() -> Result<(), String> {
    let source = "mod tests {\n    #[cfg(feature = \"x\")]\n    use crate::pricing::owner as dt;\n    fn t() {\n        dt(1);\n    }\n}\n";
    assert!(aliases_at(source, 4, "t")?.is_empty());
    Ok(())
}

#[test]
fn a_nested_fn_or_closure_parameter_of_the_alias_name_refuses_it() -> Result<(), String> {
    let nested = "mod tests {\n    use crate::pricing::owner as dt;\n    fn t() {\n        fn dt(x: i32) -> i32 { x }\n        dt(1);\n    }\n}\n";
    assert!(aliases_at(nested, 3, "t")?.is_empty());
    let closure = "mod tests {\n    use crate::pricing::owner as dt;\n    fn t() {\n        let f = |dt: fn(i32) -> i32| dt(1);\n    }\n}\n";
    assert!(aliases_at(closure, 3, "t")?.is_empty());
    Ok(())
}

#[test]
fn a_second_binding_of_the_alias_name_refuses_it() -> Result<(), String> {
    let source = "mod tests {\n    use crate::pricing::owner as dt;\n    use crate::other::owner as dt;\n    fn t() {\n        dt(1);\n    }\n}\n";
    assert!(aliases_at(source, 4, "t")?.is_empty());
    Ok(())
}

#[test]
fn a_test_local_item_that_captures_the_first_segment_refuses_the_alias() -> Result<(), String> {
    // The import is read at the file; the rewritten path would be read
    // inside the test, where its own `mod pricing` answers the first
    // segment.
    let local_mod = "use pricing::owner as dt;\nfn t() {\n    mod pricing {\n        pub fn owner(x: i32) -> i32 { x }\n    }\n    dt(1);\n}\n";
    assert!(aliases_at(local_mod, 2, "t")?.is_empty());
    let local_import =
        "use pricing::owner as dt;\nfn t() {\n    use other as pricing;\n    dt(1);\n}\n";
    assert!(aliases_at(local_import, 2, "t")?.is_empty());
    let local_fn = "use pricing::owner as dt;\nfn t() {\n    fn pricing() {}\n    dt(1);\n}\n";
    assert!(aliases_at(local_fn, 2, "t")?.is_empty());
    Ok(())
}

#[test]
fn an_uncaptured_first_segment_keeps_the_alias() -> Result<(), String> {
    let source = "use pricing::owner as dt;\nfn t() {\n    dt(1);\n}\n";
    assert_eq!(aliases_at(source, 2, "t")?, ["dt=pricing::owner"]);
    // `crate`, `self` and `super` cannot be captured by a local item.
    let rooted = "use crate::pricing::owner as dt;\nfn t() {\n    mod pricing {}\n    dt(1);\n}\n";
    assert_eq!(aliases_at(rooted, 2, "t")?, ["dt=crate::pricing::owner"]);
    Ok(())
}

#[test]
fn the_fact_and_pin_sides_read_the_same_aliases() -> Result<(), String> {
    let source = "mod tests {\n    use crate::pricing::owner as dt;\n    fn t() {\n        dt(1);\n    }\n}\n";
    let tree = crate::analysis::syntax::parse_clean_source_file(source)
        .ok_or("clean parse")?
        .tree();
    let function = tree
        .syntax()
        .descendants()
        .find_map(ra_ap_syntax::ast::Fn::cast)
        .ok_or("fn")?;
    let lines = crate::analysis::syntax::ra::LineIndex::new(source);
    let index = crate::analysis::syntax::name_scope::TreeScopeIndex::new(&tree, &lines);
    let pin_side: Vec<_> = aliases_of_fn(&function, &lines, &index)
        .into_iter()
        .map(|alias| alias.path.join("::"))
        .collect();
    let fact_side: Vec<_> = {
        let scopes = name_scopes_for_fn(source, 3, "t").ok_or("scopes")?;
        unambiguous_aliases(&scopes)
            .into_iter()
            .map(|alias| alias.path.join("::"))
            .collect()
    };
    assert_eq!(pin_side, fact_side);
    assert_eq!(pin_side, ["crate::pricing::owner"]);
    Ok(())
}

#[test]
fn the_prefilter_reads_use_items_only() {
    assert!(spells_a_renaming_import("use a::b as c;\n"));
    assert!(spells_a_renaming_import("    pub use a::b as c;\n"));
    assert!(spells_a_renaming_import("pub(crate) use a::b as c;\n"));
    assert!(spells_a_renaming_import("use a::{\n    b as c,\n};\n"));
    assert!(spells_a_renaming_import("fn t() { use a::b as c; }\n"));
    assert!(!spells_a_renaming_import("// we use a thing as it is\n"));
    assert!(!spells_a_renaming_import(
        "let x = y; // because we use it as such\n"
    ));
    assert!(!spells_a_renaming_import("let reuse = a as u8;\n"));
    assert!(!spells_a_renaming_import("use a::b;\nlet v = x as u8;\n"));
}

/// The fact pass decides per test, with the index, whether to write a
/// renaming import's calls as their path; the owner pin has only the source.
/// It answers for exactly the two texts the fact pass can hold, each with
/// its own assertion spelling. Any other body is stale, so a disagreement
/// can only lose oracle credit, never grant it.
#[test]
fn the_pin_answers_for_the_source_text_and_the_alias_written_text_only() {
    use crate::analysis::syntax::{AssertionContextRefusal, owner_pin_assertions};
    let source = "mod tests {\n    use crate::pricing::owner as dt;\n    #[test]\n    fn t() {\n        assert_eq!(dt(100), 90);\n    }\n}\n";
    let pins = owner_pin_assertions(source, &["assert_eq"]);
    let original = "fn t() {\n        assert_eq!(dt(100), 90);\n    }";
    let rewritten = original.replace("dt(100)", "crate::pricing::owner(100)");
    let key = |body: &str, text: &str| {
        pins.refusal(
            (4, 6, "t"),
            body,
            (5, text),
            &std::collections::BTreeSet::new(),
        )
    };
    let spelled = "assert_eq!(dt(100), 90);";
    let written = "assert_eq!(crate::pricing::owner(100), 90);";
    // Each text admits the assertion as that text spells it.
    assert_eq!(key(&rewritten, written), None);
    assert_eq!(key(original, spelled), None);
    // Neither text admits the other's spelling of the assertion.
    assert_eq!(
        key(&rewritten, spelled),
        Some(AssertionContextRefusal::UnidentifiedTest)
    );
    assert_eq!(
        key(original, written),
        Some(AssertionContextRefusal::UnidentifiedTest)
    );
    // A body that is neither text is stale: a half-written test, or a path
    // the pin's own alias read would not have written.
    let other = original.replace("dt(100)", "crate::other::owner(100)");
    assert_eq!(
        key(&other, "assert_eq!(crate::other::owner(100), 90);"),
        Some(AssertionContextRefusal::StaleSource)
    );
}

#[test]
fn a_glob_in_a_scope_inside_the_import_refuses_the_alias() -> Result<(), String> {
    let shadowing = "mod tests {\n    use crate::pricing::owner as dt;\n    fn t() {\n        use crate::other::*;\n        dt(1);\n    }\n}\n";
    assert!(aliases_at(shadowing, 3, "t")?.is_empty(), "{shadowing}");
    let capturing = "use pricing::owner as dt;\nfn t() {\n    use super::*;\n    dt(1);\n}\n";
    assert!(aliases_at(capturing, 2, "t")?.is_empty(), "{capturing}");
    // A glob beside the import in the same module loses to the explicit import.
    let beside = "mod tests {\n    use crate::other::*;\n    use crate::pricing::owner as dt;\n    fn t() {\n        dt(1);\n    }\n}\n";
    assert_eq!(aliases_at(beside, 4, "t")?, ["dt=crate::pricing::owner"]);
    Ok(())
}

/// Whether `body` keeps the alias `dt` once its macro inputs are read.
fn keeps_dt(body: &str) -> bool {
    let mut aliases = dt();
    super::drop_aliases_macro_input_may_bind(&mut aliases, body);
    !aliases.is_empty()
}

#[test]
fn a_macro_input_that_may_bind_the_alias_drops_it() {
    // #14508: a macro input is a token tree, so the parser builds no pattern
    // for the parameter, arm or `let` inside it.
    for body in [
        "assert_eq!((|dt: fn(i32) -> i32| dt(100))(fake), 0);",
        "assert_eq!((|dt| dt(100))(fake), 0);",
        "assert!(match pick() { Some(dt) => dt(1) == 2, None => false });",
        "assert_eq!({ let dt = fake; dt(100) }, 0);",
        "assert_eq! [ { let mut dt = fake; dt(100) }, 0 ];",
        "assert_eq!({ fn dt(_: i32) -> i32 { 0 } dt(100) }, 0);",
        "assert_eq!({ use fakes::dt; dt(100) }, 0);",
        "assert_eq!({ use fakes::other as dt; dt(100) }, 0);",
        "assert_eq!({ use fakes::*; dt(100) }, 0);",
        "assert_eq!({ use fakes::{self, *}; dt(100) }, 0);",
        "assert!(true); assert!(matches!(pick(), Some(dt) if dt(1) == 2));",
    ] {
        assert!(!keeps_dt(body), "{body}");
    }
    for body in [
        "assert_eq!(dt(100), 90);",
        "assert_eq!(dt (100), h.dt, \"dt\");",
        "assert_eq!(dt(100), m::dt(1) + dt::<u8>(1)); // |dt|",
        "assert_eq!((|x: i32| dt(x))(100), 90);",
        "assert_eq!(S { dt: dt(100) }.dt, 90);",
        "assert_eq!({ use fakes::x; dt(100) * x }, 90);",
        "assert!(my_dt != dt_2 && dt(1) == 2);",
        "let ok = !(dt == other); assert_eq!(dt(100), 90);",
    ] {
        assert!(keeps_dt(body), "{body}");
    }
}

#[test]
fn a_body_local_macro_rules_that_may_emit_a_binding_of_the_alias_drops_it() {
    // #19458: `imp!()` expands to its rules' tokens, so a `use` in a rule
    // binds the alias at the invocation; rustc calls `rival` here.
    for body in [
        "macro_rules! imp { () => { use crate::rival as dt; }; }\nimp!();\nassert_eq!(dt(100), 0);",
        "macro_rules! imp ( () => { use crate::fakes::*; } );\nimp!();\nassert_eq!(dt(100), 0);",
        "macro_rules! imp [ () => { fn dt(_: i32) -> i32 { 0 } } ];\nimp!();\nassert_eq!(dt(100), 0);",
        "macro_rules!imp{($n:ident)=>{let $n = |_: i32| 0; let dt = $n;}}\nimp!(f);\nassert_eq!(dt(100), 0);",
    ] {
        assert!(!keeps_dt(body), "{body}");
    }
    // Controls: a rule that only calls the alias binds nothing, and a macro
    // whose name merely ends in `macro_rules` is an ordinary call.
    for body in [
        "macro_rules! check { ($v:expr) => { assert_eq!(dt($v), 90); }; }\ncheck!(100);",
        "my_macro_rules! imp { use crate::rival as dt; }\nassert_eq!(dt(100), 90);",
    ] {
        assert!(keeps_dt(body), "{body}");
    }
}

/// What the scope read alone decides: whether some alias of `fn t` on
/// `line` changes `body`. The text gate must never refuse such a body.
fn scopes_rewrite(source: &str, line: usize, body: &str) -> Result<bool, String> {
    let scopes = name_scopes_for_fn(source, line, "t").ok_or("no scopes for t")?;
    Ok(rewrite_alias_calls(body, &unambiguous_aliases(&scopes)) != body)
}

fn text_gate_admits(source: &str, body: &str) -> bool {
    names_after_as(source).is_none_or(|names| names.iter().any(|name| may_call_by_name(body, name)))
}

#[test]
fn the_text_gate_admits_every_body_the_scope_read_rewrites() -> Result<(), String> {
    let imports = [
        "use crate::pricing::owner as dt;",
        "use crate::pricing::owner as r#dt;",
        "use crate::pricing::{other, owner as\tdt};",
        "use crate::pricing::owner as /* short */ dt;",
        "use crate::pricing::owner as dt/* short */;",
        "use crate::pricing::owner as dt\u{85};",
        "use crate::pricing::owner as d\u{e9}t;",
    ];
    let bodies = [
        "dt(100);",
        "dt (100);",
        "dt\n(100);",
        "dt/* why */(100);",
        "dt // why\n(100);",
        "d\u{e9}t(100);",
        "let s = \"dt(1)\";",
        "h.dt; let f = dt;",
        "other(1);",
    ];
    let mut rewritten = 0;
    let mut skipped = 0;
    for import in imports {
        for body in bodies {
            let source = format!("{import}\nfn t() {{\n{body}\n}}\n");
            let needed = scopes_rewrite(&source, 2, body)?;
            let admitted = text_gate_admits(&source, body);
            assert!(admitted || !needed, "{source}");
            rewritten += usize::from(needed);
            skipped += usize::from(!admitted);
        }
    }
    // Both answers occur: the gate is neither always open nor never needed.
    assert!(rewritten >= 15, "{rewritten}");
    assert!(skipped >= 5, "{skipped}");
    Ok(())
}

#[test]
fn names_after_as_are_whole_words_and_unknown_beside_a_comment() {
    let names = |source: &str| -> Option<Vec<String>> {
        names_after_as(source).map(|names| names.iter().map(|name| name.to_string()).collect())
    };
    assert_eq!(
        names("use a::{b as c, d as r#e}; use f as _; x as u8; assert(asx, bias, has_as);"),
        Some(vec!["c".to_string(), "e".to_string(), "u8".to_string()])
    );
    assert_eq!(names("use a::b as /* c */ d;"), None);
    assert_eq!(names("use a::b as\u{85}d;"), None);
    assert_eq!(names("use a::b as d\u{e9};"), None);
}
