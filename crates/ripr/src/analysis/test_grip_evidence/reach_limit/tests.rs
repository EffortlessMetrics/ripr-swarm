#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::*;

#[test]
fn identifiers_keep_type_shaped_tokens_outside_comments_and_strings() {
    let tokens = identifiers(
        "let v = Version::parse(\"Prerelease\"); // BuildMetadata\nassert_send_sync::<Op>();",
    );
    assert_eq!(
        tokens,
        vec![("Op".to_string(), false), ("Version".to_string(), true)]
    );
}

#[test]
fn identifiers_keep_primitive_types() {
    let tokens = identifiers("let n: u32 = width(3usize);");
    assert_eq!(tokens, vec![("u32".to_string(), false)]);
}

#[test]
fn format_strings_count_outside_failure_messages_only() {
    assert_eq!(
        format_placeholders("let s = format!(\"{}\", v);", false),
        (true, false)
    );
    assert_eq!(
        format_placeholders("println!(\"{v:#?}\");", false),
        (false, true)
    );
    assert_eq!(
        format_placeholders("write!(f, \"{:>8}\", v)", false),
        (true, false)
    );
    assert_eq!(
        format_placeholders("assert!(ok(v), \"bad {:?}\", v); x.expect(\"{}\");", false),
        (false, false)
    );
    assert_eq!(
        format_placeholders("assert_eq!(f(x), 1, \"bad {}\", v);", false),
        (false, false)
    );
    // A format string passed to another call inside an assertion runs.
    assert_eq!(
        format_placeholders("assert_eq!(format!(\"{:?}\", v), \"V\");", false),
        (false, true)
    );
    // Escaped braces and a char literal quote do not open a placeholder.
    assert_eq!(
        format_placeholders("let q = '\"'; let s = \"{{x}}\";", false),
        (false, false)
    );
}

#[test]
fn raw_strings_are_read_whole() {
    // The inner quote does not end `r#"…"#`, so the later `{:?}` is
    // still read as its own literal.
    assert_eq!(
        format_placeholders(
            "let a = r#\"say \"x\" {}\"#; let b = format!(\"{:?}\", a);",
            false
        ),
        (true, true)
    );
    assert_eq!(
        format_placeholders("let p = r\"dir\\\"; let s = format!(\"{:?}\", p);", false),
        (false, true)
    );
    assert_eq!(
        format_placeholders("let b = br\"{x}\";", false),
        (true, false)
    );
}

#[test]
fn a_paren_in_an_earlier_message_does_not_hide_the_enclosing_call() {
    // The `assert(` inside the first literal is text, not the call
    // that encloses the placeholder.
    assert_eq!(
        format_placeholders("let s = label(\"assert(\", \"{:?}\");", false),
        (false, true)
    );
    assert_eq!(
        format_placeholders("let s = f(\")\", format!(\"{}\", a));", false),
        (true, false)
    );
}

#[test]
fn type_definitions_read_struct_and_enum_fields() {
    let found = type_definitions(
        "pub struct Wrapper { inner: Amount, items: Vec<Item> }\n\
             struct Quoted(char);\n\
             struct Unit;\n\
             enum Kind { Plain(Text), Pair { left: Left } }\n\
             // struct Commented { x: Hidden }\n",
    );
    let get = |name: &str| {
        found
            .iter()
            .find(|(found, _)| found == name)
            .map(|(_, fields)| fields.iter().map(String::as_str).collect::<Vec<_>>())
    };
    assert_eq!(get("Wrapper"), Some(vec!["Amount", "Item", "Vec"]));
    assert_eq!(get("Quoted"), Some(vec!["char"]));
    assert_eq!(get("Unit"), Some(vec![]));
    assert_eq!(get("Kind"), Some(vec!["Left", "Pair", "Plain", "Text"]));
    assert_eq!(get("Commented"), None);
}

#[test]
fn block_comments_hold_no_format_strings() {
    assert_eq!(
        format_placeholders("let a = 1; /* \"{:?}\" */ let b = 2;", false),
        (false, false)
    );
    assert_eq!(
        format_placeholders("/* x */ let s = format!(\"{}\", a);", false),
        (true, false)
    );
}

#[test]
fn generic_signatures_take_type_parameters_or_impl_arguments() {
    assert!(is_generic_signature(
        "fn render<T: Display>(t: &T) -> String { t.to_string() }"
    ));
    assert!(is_generic_signature("pub fn show(t: &impl Debug) { }"));
    assert!(is_generic_signature("fn show(t: &dyn Debug) { }"));
    assert!(!is_generic_signature(
        "fn fmt<'a>(&self, f: &mut Formatter<'a>) -> Result { }"
    ));
    assert!(!is_generic_signature(
        "fn fmt(&self, f: &mut Formatter<'_>) -> Result { }"
    ));
}

#[test]
fn gated_trait_uses_read_operators_and_identifiers() {
    let uses = gated_trait_uses(
        "if a < b && v == w { list.sort(); }\nlet x: Vec<u8> = Vec::new();",
        false,
    );
    assert_eq!(
        uses,
        vec![(GatedTrait::PartialEq, "=="), (GatedTrait::Ord, "sort"),]
    );
    // `->` and generics are not comparisons.
    assert_eq!(
        gated_trait_uses("fn f() -> Option<Vec<u8>> { None }", false),
        vec![]
    );
}

#[test]
fn comparisons_read_without_spaces_and_generics_do_not() {
    // #6662 review: `a<b` compares as much as `a < b`.
    for (code, op) in [
        ("assert!(Amount(1)<Amount(2));", "<"),
        ("if a<b { }", "<"),
        ("if v[0]>w { }", ">"),
        ("if n>=MAX { }", ">="),
        ("if LIMIT<n { }", "<"),
        ("let v: Vec<u8> = f(); if v.len()>3 { }", ">"),
        // An unclosed `Low<High` must not swallow a later spaced `>`.
        ("assert!(Low<High); assert!(b > a);", ">"),
        ("if f()?<3 { }", "<"),
        ("if \"\"<s { }", "<"),
        ("assert!(Low<High); if x >= y { }", ">="),
    ] {
        assert_eq!(comparison_operator(code), Some(op), "{code}");
    }
    for code in [
        "fn f<T: Ord>(x: Vec<Option<T>>) -> Box<dyn Fn() -> u8> { g::<T>() }",
        "impl<T> From<T> for W<T> { }",
        "let x = <T as Tr>::f(); let m = a << 2; let n = b >> 1;",
        "match x { Some(_) => 1, None => 2 }",
        "let it: Vec<Vec<u8>> = x.collect::<Vec<_>>();",
    ] {
        assert_eq!(comparison_operator(code), None, "{code}");
    }
}

#[test]
fn a_test_that_expects_a_panic_runs_its_failure_formatting() {
    // #6662 review: a `#[should_panic]` test passes through its panic
    // message and its failing `assert_eq!`.
    let body = "assert_eq!(Amount(1), Amount(2), \"{}\", note);";
    assert_eq!(
        gated_trait_uses(body, false),
        vec![(GatedTrait::PartialEq, "assert_eq")]
    );
    assert_eq!(
        gated_trait_uses(body, true),
        vec![
            (GatedTrait::Display, "{}"),
            (GatedTrait::Debug, "assert_eq"),
            (GatedTrait::PartialEq, "assert_eq"),
        ]
    );
    assert_eq!(
        gated_trait_uses("let n = parse(s).unwrap();", true),
        vec![
            (GatedTrait::Debug, "unwrap"),
            (GatedTrait::FromStr, "parse")
        ]
    );
    assert_eq!(
        gated_trait_uses("let n = parse(s).unwrap();", false),
        vec![(GatedTrait::FromStr, "parse")]
    );
    // #6662 review: a multi-byte character before the call name.
    assert_eq!(
        format_placeholders("x→assert!(ok, \"{:?}\", v);", false),
        (false, false)
    );
    assert_eq!(
        format_placeholders("panic!(\"{:?}\", v);", true),
        (false, true)
    );
}

#[test]
fn impl_trait_name_reads_the_trait_segment() {
    assert_eq!(
        impl_trait_name("src/display.rs::impl fmt::Display for Version::fmt").as_deref(),
        Some("Display")
    );
    assert_eq!(
        impl_trait_name("src/serde.rs::impl Deserialize<'de> for Version::deserialize").as_deref(),
        Some("Deserialize")
    );
    assert_eq!(impl_trait_name("src/lib.rs::impl Version::parse"), None);
    assert_eq!(
        GatedTrait::of_owner("src/serde.rs::impl Visitor<'de> for V::visit_str"),
        Some(GatedTrait::Serde)
    );
    assert_eq!(
        GatedTrait::of_owner("src/ast.rs::impl Visitor for Walk::visit"),
        None
    );
}

// A derive witness's test calls nothing on the path, so the summary must
// not say it calls the expanding function (#6924).
#[test]
fn transitive_summary_names_a_derive_entry_without_claiming_a_call() {
    let mut witness = TransitiveWitness {
        test_name: "test_display".to_string(),
        test_file: std::path::PathBuf::from("tests/it.rs"),
        test_line: 3,
        entry_symbol: "derive_error".to_string(),
        other_test_count: 0,
        via_derive: Some("Error".to_string()),
    };

    let summary = transitive_summary("fmt_impl", &witness);
    assert!(summary.contains(
        "`test_display` (tests/it.rs:3) is in a file that applies `#[derive(Error)]`, expanded by `derive_error`, which may lead to `fmt_impl`"
    ));
    assert!(!summary.contains("calls `derive_error`"));

    witness.via_derive = None;
    assert!(transitive_summary("fmt_impl", &witness).contains("calls `derive_error`"));
}

fn function(id: &str, line: usize) -> FunctionSummary {
    FunctionSummary {
        id: crate::domain::SymbolId(id.to_string()),
        name: "run".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: line,
        end_line: line,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: crate::analysis::facts::FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

// Membership stays by id, as it was when the set held id strings: two
// functions sharing an id are one entry, listed or not, and a function
// outside the production list with a new id gets an entry of its own.
#[test]
fn reached_ids_track_membership_by_id() {
    let first = function("src/lib.rs::A::run", 1);
    let twin = function("src/lib.rs::A::run", 2);
    let other = function("src/lib.rs::B::run", 3);
    let unlisted = function("src/lib.rs::C::run", 4);
    let unlisted_twin = function("src/lib.rs::B::run", 5);
    let production = [&other, &first, &twin];
    let mut reached = ReachedIds::new(&production);

    assert_eq!(reached.position(&first), 1);
    assert_eq!(reached.position(&twin), 2);
    assert_eq!(reached.position(&unlisted), usize::MAX);
    assert!(!reached.contains(&twin));
    assert!(reached.insert(&first));
    assert!(reached.contains(&twin));
    assert!(!reached.insert(&twin));
    assert!(!reached.contains(&other));
    assert!(!reached.contains(&unlisted));
    assert!(reached.insert(&unlisted));
    assert!(reached.contains(&unlisted));
    assert!(!reached.insert(&unlisted));
    assert!(!reached.contains(&other));
    // An unlisted function sharing a listed id shares its entry.
    assert!(reached.insert(&unlisted_twin));
    assert!(reached.contains(&other));
    assert!(!reached.insert(&other));
}

#[test]
fn every_producer_summary_carries_a_token_summary_limit_kind_reads() {
    // #19586: `unresolved_reach_limit_for_owner` skips the producer when the
    // stage summary has no limit-kind token. That is exact only while every
    // producer summary carries its own kind's token.
    let test_mention = TypeMention::Test {
        name: "renders".to_string(),
        file: PathBuf::from("tests/amount.rs"),
        line: 2,
    };
    let root = DispatchRoot {
        id: "src/lib.rs::Amount::fmt".to_string(),
        method: "fmt".to_string(),
        self_type: "Amount".to_string(),
        file: PathBuf::from("src/lib.rs"),
        line: 3,
    };
    let mut summaries: Vec<(String, StaticLimitKind)> = vec![
        (
            trait_dispatch_summary("fmt", "Amount", &test_mention, None),
            StaticLimitKind::RustTraitDispatchUnresolved,
        ),
        (
            dispatch_reached_summary("inner", &root, &test_mention, None),
            StaticLimitKind::RustTraitDispatchUnresolved,
        ),
    ];
    for test_file in ["tests/it.rs", "src/lib.rs"] {
        let witness = TransitiveWitness {
            test_name: "calls_in".to_string(),
            test_file: PathBuf::from(test_file),
            test_line: 3,
            entry_symbol: "entry".to_string(),
            other_test_count: 0,
            via_derive: None,
        };
        summaries.push((
            transitive_summary("owner", &witness),
            transitive_reach_limit_kind(&witness.test_file),
        ));
    }
    // "test body" is the host a macro in the test itself is recorded under.
    for macro_host in ["test body", "outer"] {
        let witness = MacroReachWitness {
            test_name: "calls_in".to_string(),
            test_file: PathBuf::from("src/lib.rs"),
            test_line: 3,
            entry_symbol: "entry".to_string(),
            macro_name: "check".to_string(),
            macro_file: PathBuf::from("src/lib.rs"),
            macro_line: 9,
            macro_host: macro_host.to_string(),
            other_test_count: 0,
        };
        summaries.push((
            macro_summary("owner", &witness),
            macro_reach_limit_kind(&witness.macro_host),
        ));
    }
    let kinds: BTreeSet<&str> = summaries.iter().map(|(_, kind)| kind.as_str()).collect();
    assert_eq!(kinds.len(), 5, "fixture control: all five kinds appear");
    for (summary, kind) in &summaries {
        assert!(summary.contains(kind.as_str()), "{summary}");
        assert_eq!(summary_limit_kind(summary), Some(*kind), "{summary}");
    }
    assert_eq!(
        summary_limit_kind("Related tests reach the owner by name only"),
        None
    );
}

const VERSION_DISPLAY: &str = "src/lib.rs::impl fmt::Display for Version::fmt";
const OP_DISPLAY: &str = "src/lib.rs::impl fmt::Display for Op::fmt";

fn record(index: &mut TypeMentionIndex, site: &str, line: usize, types: Option<&[&str]>) {
    index.add_trait_uses_for(
        &[(GatedTrait::Display, "{}")],
        site,
        std::path::Path::new("src/lib.rs"),
        line,
        types.map(|types| types.iter().copied()),
    );
}

fn use_site(index: &TypeMentionIndex, owner_id: &str) -> Option<(String, usize)> {
    match index.trait_use(owner_id) {
        Ok(Some((gated, found))) => {
            assert_eq!(gated, GatedTrait::Display);
            Some((found.site.clone(), found.line))
        }
        Ok(None) | Err(()) => None,
    }
}

#[test]
fn a_per_type_use_lets_only_the_types_it_names_dispatch() {
    let mut index = TypeMentionIndex::default();
    assert_eq!(
        GatedTrait::of_owner(VERSION_DISPLAY),
        Some(GatedTrait::Display)
    );
    assert!(!index.may_dispatch(VERSION_DISPLAY));
    record(&mut index, "render", 3, Some(&["Version", "u32"]));
    assert_eq!(
        use_site(&index, VERSION_DISPLAY),
        Some(("render".to_string(), 3))
    );
    assert_eq!(use_site(&index, OP_DISPLAY), None);
    // The first use recorded for a type stands.
    record(&mut index, "later", 9, Some(&["Version", "Op"]));
    assert_eq!(
        use_site(&index, VERSION_DISPLAY),
        Some(("render".to_string(), 3))
    );
    assert_eq!(use_site(&index, OP_DISPLAY), Some(("later".to_string(), 9)));
}

#[test]
fn an_any_type_use_answers_every_type_before_and_after_per_type_uses() {
    let mut index = TypeMentionIndex::default();
    record(&mut index, "render", 3, Some(&["Version"]));
    record(&mut index, "a_test", 7, None);
    // The any-type use is read first, also for a type recorded earlier.
    assert_eq!(
        use_site(&index, VERSION_DISPLAY),
        Some(("a_test".to_string(), 7))
    );
    assert_eq!(
        use_site(&index, OP_DISPLAY),
        Some(("a_test".to_string(), 7))
    );
    // Later uses change no answer: the first any-type use stands and a
    // per-type use is not needed.
    record(&mut index, "other_test", 8, None);
    record(&mut index, "late", 9, Some(&["Op"]));
    // The unreadable per-type use is not stored.
    assert!(
        index
            .trait_uses
            .get(&GatedTrait::Display)
            .is_some_and(|uses| uses.any_type.is_some() && !uses.by_type.contains_key("Op"))
    );
    assert_eq!(
        use_site(&index, VERSION_DISPLAY),
        Some(("a_test".to_string(), 7))
    );
    assert_eq!(
        use_site(&index, OP_DISPLAY),
        Some(("a_test".to_string(), 7))
    );
}

#[test]
fn held_types_walk_the_fields_once_per_self_type() {
    let mut index = TypeMentionIndex::default();
    let fields = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    index
        .field_types
        .insert("Outer".to_string(), fields(&["Inner", "u32"]));
    index
        .field_types
        .insert("Inner".to_string(), fields(&["Leaf", "Outer"]));
    let before = HELD_TYPE_WALKS.with(std::cell::Cell::get);
    let first = index.held_types("Outer");
    let again = index.held_types("Outer");
    let expected: BTreeSet<String> = fields(&["Inner", "Leaf", "Outer", "u32"]);
    assert_eq!(*first, expected);
    assert_eq!(*again, expected);
    assert_eq!(HELD_TYPE_WALKS.with(std::cell::Cell::get) - before, 1);
    let unknown: BTreeSet<String> = fields(&["Missing"]);
    assert_eq!(*index.held_types("Missing"), unknown);
}

// Through the production reader: two methods that format a field of `self`
// record the use for the types `Outer` holds, the first method's site
// stands, and the second method's lookup of `Outer` is served from the memo.
#[test]
fn methods_on_one_self_type_share_its_held_types_and_the_first_use_stands() {
    let method = |name: &str, line: usize| {
        let mut method = function(&format!("src/lib.rs::impl Render for Outer::{name}"), line);
        method.name = name.to_string();
        method.body = format!("fn {name}(&self) -> String {{ self.inner.to_string() }}").into();
        method
    };
    let mut index = TypeMentionIndex::default();
    let fields = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    index
        .field_types
        .insert("Outer".to_string(), fields(&["Inner"]));
    index
        .field_types
        .insert("Inner".to_string(), fields(&["Leaf"]));
    let before = HELD_TYPE_WALKS.with(std::cell::Cell::get);
    index.add_function_trait_uses(&method("first", 3));
    assert_eq!(HELD_TYPE_WALKS.with(std::cell::Cell::get) - before, 1);
    index.add_function_trait_uses(&method("second", 9));
    assert_eq!(HELD_TYPE_WALKS.with(std::cell::Cell::get) - before, 1);
    for held in ["Outer", "Inner", "Leaf"] {
        assert_eq!(
            use_site(
                &index,
                &format!("src/lib.rs::impl fmt::Display for {held}::fmt")
            ),
            Some(("first".to_string(), 3)),
            "{held}"
        );
    }
    // A type the bodies neither name nor hold does not dispatch.
    assert_eq!(use_site(&index, OP_DISPLAY), None);
}
