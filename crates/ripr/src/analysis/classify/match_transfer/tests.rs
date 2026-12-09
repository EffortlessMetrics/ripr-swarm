#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::match_transfer"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::facts::{FunctionSummary, RustIndex};
use crate::domain::SymbolId;
use std::path::PathBuf;

fn match_fn(name: &str, body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("src/lib.rs::{name}")),
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 10,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn inputs(pairs: &[(&str, &str)]) -> ExactInputs {
    let mut inputs = ExactInputs::new();
    for (parameter, literal) in pairs {
        inputs.insert(parameter.to_string(), literal.to_string());
    }
    inputs
}

fn root_eval(index: &RustIndex) -> HelperEval<'_> {
    HelperEval::root(index, true)
}

fn returned(helper: &FunctionSummary, kind: &str) -> Result<String, String> {
    let index = RustIndex::default();
    let eval = root_eval(&index);
    let bound = inputs(&[("kind", kind)]);
    match match_return_value(helper, &bound, &eval) {
        Some(value) => match value {
            TypedValue::Str(text) => Ok(text),
            other => Err(format!("expected a string value, got {}", other.render())),
        },
        None => Err("match must resolve over an exact input".into()),
    }
}

const BODY: &str = "pub fn label(kind: &str) -> &'static str {
    match kind {
        \"word\" => \"alpha\",
        \"text\" => \"beta\",
        _ => \"other\",
    }
}";

#[test]
fn match_resolves_each_supported_arm() -> Result<(), String> {
    let helper = match_fn("label", BODY);
    assert_eq!(returned(&helper, "\"word\"")?, "alpha");
    assert_eq!(returned(&helper, "\"text\"")?, "beta");
    // A value no literal arm names reaches the wildcard in order.
    assert_eq!(returned(&helper, "\"other\"")?, "other");
    Ok(())
}

#[test]
fn wildcard_and_duplicate_arms_respect_source_order() -> Result<(), String> {
    // A wildcard placed first wins everything, exactly like the
    // Rust match; a duplicate literal keeps the first arm.
    let reordered = BODY.replace(
        "        \"word\" => \"alpha\",\n        \"text\" => \"beta\",\n        _ => \"other\",",
        "        _ => \"first\",\n        \"word\" => \"alpha\",\n        \"word\" => \"second\",",
    );
    assert_ne!(reordered, BODY, "the reordered-arm substitution must apply");
    let helper = match_fn("label", &reordered);
    assert_eq!(returned(&helper, "\"word\"")?, "first");
    assert_eq!(returned(&helper, "\"text\"")?, "first");
    Ok(())
}

#[test]
fn no_matching_arm_without_wildcard_stops() -> Result<(), String> {
    let no_wildcard = BODY.replace("        _ => \"other\",\n", "");
    assert_ne!(
        no_wildcard, BODY,
        "the wildcard-removal substitution must apply"
    );
    let helper = match_fn("label", &no_wildcard);
    let index = RustIndex::default();
    let eval = root_eval(&index);
    let bound = inputs(&[("kind", "\"other\"")]);
    assert!(
        match_return_value(&helper, &bound, &eval).is_none(),
        "a scrutinee no literal names and no wildcard catches must stop"
    );
    Ok(())
}

#[test]
fn guard_binding_range_and_computed_shapes_fail_closed() -> Result<(), String> {
    let cases: [(&str, &str); 9] = [
        (
            "guard with an unresolvable operand",
            "        \"word\" if kind.len() > other => \"alpha\",",
        ),
        (
            "guard with an unsupported method call",
            "        \"word\" if kind.starts_with(\"w\") => \"alpha\",",
        ),
        ("bare binding pattern", "        word => \"alpha\","),
        (
            "binding alternative",
            "        \"text\" | word => \"alpha\",",
        ),
        ("range pattern", "        \"a\"..=\"z\" => \"alpha\","),
        (
            "computed argument in a call value",
            "        \"word\" => pick(kind.trim()),",
        ),
        (
            "char literal against a string scrutinee",
            "        'w' => \"alpha\",",
        ),
        (
            "mixed-type alternatives",
            "        'w' | \"word\" => \"alpha\",",
        ),
        ("char range pattern", "        'a'..='z' => \"alpha\","),
    ];
    let index = RustIndex::default();
    let eval = root_eval(&index);
    for (name, arm) in cases {
        let body = BODY.replace("        \"word\" => \"alpha\",", arm);
        assert_ne!(body, BODY, "the {name} substitution must apply");
        let helper = match_fn("label", &body);
        assert!(
            match_return_value(&helper, &inputs(&[("kind", "\"word\"")]), &eval).is_none(),
            "a {name} arm must refuse the match"
        );
    }
    Ok(())
}

fn index_with_source(source: &str) -> RustIndex {
    let mut index = RustIndex::default();
    index.insert_file_only(
        PathBuf::from("src/lib.rs"),
        crate::analysis::facts::FileFacts {
            source: source.into(),
            ..Default::default()
        },
    );
    index
}

const BINDING_BODY: &str = "pub fn label(kind: &str) -> &'static str {
    match kind {
        \"word\" => \"alpha\",
        other => \"beta\",
    }
}";

#[test]
fn a_fresh_lowercase_binding_is_a_catch_all_in_source_order() -> Result<(), String> {
    let helper = match_fn("label", BINDING_BODY);
    let index = index_with_source(BINDING_BODY);
    let eval = root_eval(&index);
    let value = |kind: &str| {
        match_return_value(&helper, &inputs(&[("kind", kind)]), &eval).map(|value| value.render())
    };
    assert_eq!(value("\"word\"").as_deref(), Some("\"alpha\""));
    assert_eq!(value("\"anything\"").as_deref(), Some("\"beta\""));
    // A glob inside `#[cfg(test)] mod tests` is not the helper's scope.
    let index = index_with_source(&format!(
        "{BINDING_BODY}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n}}\n"
    ));
    let eval = root_eval(&index);
    assert_eq!(
        match_return_value(&helper, &inputs(&[("kind", "\"anything\"")]), &eval)
            .map(|value| value.render())
            .as_deref(),
        Some("\"beta\"")
    );
    // A binding placed first wins everything, like `_`.
    let first = BINDING_BODY.replace(
        "        \"word\" => \"alpha\",\n        other => \"beta\",",
        "        other => \"beta\",\n        \"word\" => \"alpha\",",
    );
    assert_ne!(first, BINDING_BODY, "the reorder substitution must apply");
    let helper = match_fn("label", &first);
    let eval_first = root_eval(&index);
    assert_eq!(
        match_return_value(&helper, &inputs(&[("kind", "\"word\"")]), &eval_first)
            .map(|value| value.render())
            .as_deref(),
        Some("\"beta\"")
    );
    Ok(())
}

#[test]
fn blanking_test_modules_keeps_byte_offsets_with_non_ascii_text() {
    let source = "#[cfg(test)]\nmod a { const s: &str = \"é—ü\"; }\n#[cfg(test)]\nmod b { const word: u8 = 1; }\nfn keep() {}\n";
    let blanked = without_test_modules(source);
    assert_eq!(blanked.len(), source.len());
    assert!(!blanked.contains("word") && !blanked.contains('é'));
    assert!(blanked.contains("fn keep()"));
}

#[test]
fn a_bare_name_that_may_be_an_item_or_is_not_a_plain_binding_refuses() {
    let helper = match_fn("label", BINDING_BODY);
    for (name, source) in [
        ("a constant", "const other: &str = \"x\";\n"),
        ("a static", "static other: &str = \"x\";\n"),
        ("a module glob", "use consts::*;\n"),
        ("an import", "use consts::other;\n"),
        ("a renamed import", "use consts::Other as other;\n"),
        ("a unit struct", "struct other;\n"),
        ("a function", "fn other() {}\n"),
        ("a type alias", "type other = u8;\n"),
        ("an include", "include!(\"consts.rs\");\n"),
        ("an item macro", "generate_consts!();\n"),
        ("a path item macro", "mac::generate! { }\n"),
        ("a macro definition", "macro_rules! m { () => {}; }\n"),
        (
            "a module-level glob beside a test glob",
            "use consts::*;\n#[cfg(test)]\nmod tests {\n    use super::*;\n}\n",
        ),
    ] {
        let index = index_with_source(&format!("{source}{BINDING_BODY}"));
        let eval = root_eval(&index);
        // A scrutinee an earlier literal arm names never reaches the
        // name; one it does not name would, so it refuses.
        assert!(
            match_return_value(&helper, &inputs(&[("kind", "\"anything\"")]), &eval).is_none(),
            "{name} must refuse a scrutinee that reaches the bare name"
        );
    }
    // No file text to read: fail closed.
    let empty = RustIndex::default();
    let eval = root_eval(&empty);
    assert!(match_return_value(&helper, &inputs(&[("kind", "\"x\"")]), &eval).is_none());
    // A guard or a value that needs the bound scrutinee, a capitalized
    // name and a `ref`/`mut` binding are not read.
    for arm in [
        "        other if other.len() > 1 => \"beta\",",
        "        other => pick(other),",
        "        Other => \"beta\",",
        "        ref other => \"beta\",",
        "        mut other => \"beta\",",
    ] {
        let body = BINDING_BODY.replace("        other => \"beta\",", arm);
        assert_ne!(body, BINDING_BODY, "the {arm} substitution must apply");
        let helper = match_fn("label", &body);
        let index = index_with_source(&body);
        let eval = root_eval(&index);
        assert!(
            match_return_value(&helper, &inputs(&[("kind", "\"x\"")]), &eval).is_none(),
            "{arm} must refuse the match"
        );
    }
}

#[test]
fn guarded_arms_evaluate_over_exact_inputs() -> Result<(), String> {
    // RIPR-SPEC-0164 (spec-b-0164-guard-arm): a guard the shared
    // authorities can evaluate selects the arm exactly, like the
    // Rust match; a guard that evaluates false falls through in
    // source order.
    let guarded = BODY.replace(
        "        \"word\" => \"alpha\",",
        "        \"word\" if kind.len() > 2 => \"alpha\",",
    );
    assert_ne!(guarded, BODY, "the guarded-arm substitution must apply");
    let helper = match_fn("label", &guarded);
    assert_eq!(returned(&helper, "\"word\"")?, "alpha");

    // The same guard shape against a scrutinee that fails it falls
    // through to the later literal arm instead.
    let len_guarded = BODY.replace(
        "        \"word\" => \"alpha\",",
        "        \"word\" if kind.len() > 5 => \"alpha\",\n        \"word\" => \"second\",",
    );
    let helper_len = match_fn("label", &len_guarded);
    assert_eq!(returned(&helper_len, "\"word\"")?, "second");

    // A guard applies to a whole alternative.
    let alt_guarded = BODY.replace(
        "        \"word\" => \"alpha\",",
        "        \"word\" | \"text\" if kind.len() > 2 => \"alpha\",",
    );
    let helper_alt = match_fn("label", &alt_guarded);
    assert_eq!(returned(&helper_alt, "\"word\"")?, "alpha");
    assert_eq!(returned(&helper_alt, "\"text\"")?, "alpha");

    // A wildcard guard decides between two wildcard arms: with no
    // literal arms left, the guarded wildcard takes the scrutinee
    // that passes its guard and the plain wildcard takes the rest.
    let wildcard_guarded = BODY.replace(
        "        \"word\" => \"alpha\",\n        \"text\" => \"beta\",\n        _ => \"other\",",
        "        _ if kind.len() > 2 => \"other\",\n        _ => \"short\",",
    );
    assert_ne!(
        wildcard_guarded, BODY,
        "the wildcard-guard substitution must apply"
    );
    let helper_wild = match_fn("label", &wildcard_guarded);
    assert_eq!(returned(&helper_wild, "\"word\"")?, "other");
    assert_eq!(returned(&helper_wild, "\"hi\"")?, "short");

    // String equality is exact too.
    let eq_guarded = BODY.replace(
        "        \"word\" => \"alpha\",",
        "        \"word\" if kind == \"word\" => \"alpha\",",
    );
    let helper_eq = match_fn("label", &eq_guarded);
    assert_eq!(returned(&helper_eq, "\"word\"")?, "alpha");
    Ok(())
}

#[test]
fn parenthesized_guards_evaluate_like_bare_ones() -> Result<(), String> {
    // Rust permits parentheses around the whole comparison, doubled
    // too; stripping balanced outer parens keeps the guard exactly
    // resolvable instead of downgrading the match to unknown.
    for guard in [
        "\"word\" if (kind.len() > 2) => \"alpha\",",
        "\"word\" if ((kind.len() > 2)) => \"alpha\",",
        "\"word\" if (kind.len()) > 2 => \"alpha\",",
    ] {
        let body = BODY.replace(
            "        \"word\" => \"alpha\",",
            &format!("        {guard}"),
        );
        assert_ne!(body, BODY, "the {guard} substitution must apply");
        let helper = match_fn("label", &body);
        assert_eq!(
            returned(&helper, "\"word\"")?,
            "alpha",
            "{guard} must select the arm"
        );
    }

    // An unbalanced paren is not rescued: the guard stays unevaluable
    // and the whole match refuses fail-closed.
    let unbalanced = BODY.replace(
        "        \"word\" => \"alpha\",",
        "        \"word\" if (kind.len() > 2 => \"alpha\",",
    );
    let index = RustIndex::default();
    let eval = root_eval(&index);
    let helper = match_fn("label", &unbalanced);
    assert!(
        match_return_value(&helper, &inputs(&[("kind", "\"word\"")]), &eval).is_none(),
        "an unbalanced guard paren must refuse the match"
    );

    // A literal paren is content inside quotes, never structure.
    let quoted = BODY.replace(
        "        \"word\" => \"alpha\",",
        "        \"w(ord\" if kind == \"w(ord\" => \"alpha\",",
    );
    let helper_quoted = match_fn("label", &quoted);
    assert_eq!(returned(&helper_quoted, "\"w(ord\"")?, "alpha");
    Ok(())
}

#[test]
fn non_literal_scrutinee_and_non_tail_bodies_fail_closed() -> Result<(), String> {
    let index = RustIndex::default();
    let eval = root_eval(&index);
    // String-literal arms against a char scrutinee do not compile;
    // refuse rather than guess a match.
    let char_scrutinee = BODY.replace("match kind", "match c");
    let helper = match_fn("label", &char_scrutinee);
    let bound = inputs(&[("c", "'a'")]);
    assert!(
        match_return_value(&helper, &bound, &eval).is_none(),
        "a scrutinee of the other literal type must refuse the match"
    );
    // An integer scrutinee is outside the string/char lattice.
    let integer = BODY.replace("match kind", "match n");
    let helper_int = match_fn("label", &integer);
    assert!(
        match_return_value(&helper_int, &inputs(&[("n", "7")]), &eval).is_none(),
        "an integer scrutinee must refuse the match"
    );
    // A statement after the closing brace is not the pinned shape.
    let with_tail = BODY.replace("    }\n}", "    }\n    kind\n}");
    assert_ne!(
        with_tail, BODY,
        "the tail-statement substitution must apply"
    );
    let helper2 = match_fn("label", &with_tail);
    assert!(
        match_return_value(&helper2, &inputs(&[("kind", "\"word\"")]), &eval).is_none(),
        "a body with a statement after the match must refuse"
    );
    // An unresolvable scrutinee never guesses.
    let unknown = BODY.replace("match kind", "match unknown_var");
    let helper3 = match_fn("label", &unknown);
    assert!(
        match_return_value(&helper3, &inputs(&[("kind", "\"word\"")]), &eval).is_none(),
        "an unbound scrutinee must refuse the match"
    );
    Ok(())
}

#[test]
fn alternative_patterns_select_each_listed_literal() -> Result<(), String> {
    let body = BODY.replace(
        "        \"word\" => \"alpha\",",
        "        \"word\" | \"term\" => \"alpha\",",
    );
    assert_ne!(body, BODY, "the alternative substitution must apply");
    let helper = match_fn("label", &body);
    assert_eq!(returned(&helper, "\"word\"")?, "alpha");
    assert_eq!(returned(&helper, "\"term\"")?, "alpha");
    assert_eq!(returned(&helper, "\"text\"")?, "beta");
    // A scrutinee neither alternative names falls to the wildcard.
    assert_eq!(returned(&helper, "\"wor\"")?, "other");
    Ok(())
}

#[test]
fn escaped_patterns_decode_like_the_callers_literal() -> Result<(), String> {
    let body = BODY.replace(
        "        \"word\" => \"alpha\",",
        "        \"a\\tb\" | \"c|d\" => \"alpha\",",
    );
    assert_ne!(body, BODY, "the escaped-pattern substitution must apply");
    let helper = match_fn("label", &body);
    // The tab decodes on both sides; the `|` inside a literal is
    // part of the string, not an alternative separator.
    assert_eq!(returned(&helper, "\"a\\tb\"")?, "alpha");
    assert_eq!(returned(&helper, "\"c|d\"")?, "alpha");
    // The two-character text `\t` is not the decoded tab.
    assert_eq!(returned(&helper, "\"a\\\\tb\"")?, "other");
    assert_eq!(returned(&helper, "\"c\"")?, "other");
    Ok(())
}

#[test]
fn char_scrutinee_selects_char_arms_in_source_order() -> Result<(), String> {
    let body = "pub fn tag(c: char) -> &'static str {
    match c {
        'a' | 'b' => \"low\",
        'c' => \"third\",
        _ => \"other\",
    }
}";
    let helper = match_fn("tag", body);
    let index = RustIndex::default();
    let eval = root_eval(&index);
    for (input, expected) in [
        ("'a'", "low"),
        ("'b'", "low"),
        ("'c'", "third"),
        ("'z'", "other"),
    ] {
        match match_return_value(&helper, &inputs(&[("c", input)]), &eval) {
            Some(TypedValue::Str(text)) => assert_eq!(text, expected, "input {input}"),
            other => return Err(format!("expected {expected} for {input}, got {other:?}")),
        }
    }
    Ok(())
}

#[test]
fn nested_call_values_resolve_within_the_hop_bound() -> Result<(), String> {
    // One self-recursive helper: label_of("word") re-enters with
    // "text" — two distinct (helper, inputs) states on one path,
    // inside the hop bound. The real entry (helper_return_value)
    // owns the depth accounting, so the test goes through it.
    let body = BODY.replace(
        "        \"word\" => \"alpha\",",
        "        \"word\" => label_of(\"text\"),",
    );
    assert_ne!(body, BODY, "the nested-call substitution must apply");
    let helper = match_fn("label_of", &body);
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![helper.clone()],
        ..Default::default()
    });
    let eval = root_eval(&index);
    let bound = inputs(&[("kind", "\"word\"")]);
    match super::super::helper_transfer::helper_return_value(&helper, &bound, &eval) {
        Some(TypedValue::Str(text)) => assert_eq!(text, "beta"),
        other => {
            return Err(format!(
                "expected the nested call to resolve, got {other:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn repeated_states_and_beyond_bound_chains_refuse() -> Result<(), String> {
    // `_ => label_of(kind)` re-enters the same (helper, inputs)
    // state: a true cycle refuses.
    let cyclic = BODY.replace("        _ => \"other\",", "        _ => label_of(kind),");
    assert_ne!(cyclic, BODY, "the cycle substitution must apply");
    let helper = match_fn("label_of", &cyclic);
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![helper.clone()],
        ..Default::default()
    });
    let eval = root_eval(&index);
    let bound = inputs(&[("kind", "\"zz\"")]);
    assert!(
        super::super::helper_transfer::helper_return_value(&helper, &bound, &eval).is_none(),
        "a repeated (helper, inputs) state must refuse"
    );

    // A self-chain: c -> b -> a is three evaluations (inside the
    // bound); d -> c -> b -> a is four (beyond it).
    let chain = "pub fn label_of(kind: &str) -> &'static str {
    match kind {
        \"a\" => \"alpha\",
        \"b\" => label_of(\"a\"),
        \"c\" => label_of(\"b\"),
        \"d\" => label_of(\"c\"),
    }
}";
    let chained = match_fn("label_of", chain);
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![chained.clone()],
        ..Default::default()
    });
    let eval = root_eval(&index);
    let inside = inputs(&[("kind", "\"c\"")]);
    match super::super::helper_transfer::helper_return_value(&chained, &inside, &eval) {
        Some(TypedValue::Str(text)) => assert_eq!(text, "alpha"),
        other => {
            return Err(format!(
                "expected the in-bound chain to resolve, got {other:?}"
            ));
        }
    }
    let beyond = inputs(&[("kind", "\"d\"")]);
    assert!(
        super::super::helper_transfer::helper_return_value(&chained, &beyond, &eval).is_none(),
        "a chain beyond the hop bound must refuse"
    );
    Ok(())
}

#[test]
fn literal_tail_callee_values_resolve_and_ambiguous_tails_refuse() -> Result<(), String> {
    let label = match_fn(
        "label_of",
        "pub fn label_of(kind: &str) -> &'static str {
    match kind {
        \"word\" => pick(kind),
        _ => \"other\",
    }
}",
    );
    let index_with = |pick_body: &str| {
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![label.clone(), match_fn("pick", pick_body)],
            ..Default::default()
        })
    };
    let resolve = |index: &RustIndex| {
        let eval = root_eval(index);
        super::super::helper_transfer::helper_return_value(
            &label,
            &inputs(&[("kind", "\"word\"")]),
            &eval,
        )
    };
    let single = index_with("fn pick(_kind: &str) -> &'static str {\n    \"alpha\"\n}");
    match resolve(&single) {
        Some(TypedValue::Str(text)) => assert_eq!(text, "alpha"),
        other => {
            return Err(format!(
                "expected the literal callee to resolve, got {other:?}"
            ));
        }
    }
    // Two literal lines are not one tail value.
    let two = index_with("fn pick(_kind: &str) -> &'static str {\n    \"alpha\"\n    \"beta\"\n}");
    assert!(resolve(&two).is_none(), "two literal lines must refuse");
    // A quote-bounded expression is not a whole literal.
    let concat = index_with("fn pick(_kind: &str) -> String {\n    \"a\" + \"b\"\n}");
    assert!(
        resolve(&concat).is_none(),
        "a quoted expression must refuse, got {:?}",
        resolve(&concat)
    );
    // A computed tail is not a whole literal.
    let computed = index_with("fn pick(kind: &str) -> String {\n    kind.to_uppercase()\n}");
    assert!(resolve(&computed).is_none(), "a computed tail must refuse");
    Ok(())
}

#[test]
fn a_discarded_literal_statement_does_not_displace_a_binding_tail() {
    let label = match_fn(
        "label_of",
        "pub fn label_of(kind: &str) -> &'static str {\n    match kind {\n        \"word\" => pick(kind),\n        _ => \"other\",\n    }\n}",
    );
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![
            label.clone(),
            match_fn(
                "pick",
                "fn pick(_k: &str) -> &'static str {\n    \"unused\";\n    let value = \"alpha\";\n    value\n}",
            ),
        ],
        ..Default::default()
    });
    let eval = root_eval(&index);
    let value = super::super::helper_transfer::helper_return_value(
        &label,
        &inputs(&[("kind", "\"word\"")]),
        &eval,
    );
    assert!(value.is_some(), "the let-bound tail must still resolve");
}

#[test]
fn a_literal_ending_in_r_or_a_raw_identifier_is_still_a_literal_tail() -> Result<(), String> {
    let label = match_fn(
        "label_of",
        "pub fn label_of(kind: &str) -> &'static str {\n    match kind {\n        \"word\" => pick(kind),\n        _ => \"other\",\n    }\n}",
    );
    // `r` ending a literal or an identifier is not a raw-string opener.
    for (body, expected) in [
        (
            "fn pick(_k: &str) -> &'static str {\n    \"other\"\n}",
            "other",
        ),
        (
            "fn pick(_k: &str) -> &'static str {\n    \"user\"\n}",
            "user",
        ),
        (
            "fn pick(_k: &str) -> &'static str {\n    \"color\"\n}",
            "color",
        ),
        ("fn pick(_k: &str) -> &'static str {\n    \"#\"\n}", "#"),
        (
            "fn pick(_k: &str) -> &'static str {\n    // a raw ident r#type\n    \"alpha\"\n}",
            "alpha",
        ),
    ] {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![label.clone(), match_fn("pick", body)],
            ..Default::default()
        });
        let eval = root_eval(&index);
        match super::super::helper_transfer::helper_return_value(
            &label,
            &inputs(&[("kind", "\"word\"")]),
            &eval,
        ) {
            Some(TypedValue::Str(text)) => assert_eq!(text, expected, "{body}"),
            other => return Err(format!("{body}: expected Str({expected:?}), got {other:?}")),
        }
    }
    Ok(())
}

#[test]
fn raw_string_interiors_async_bodies_and_early_returns_are_not_literal_tails() {
    let label = match_fn(
        "label_of",
        "pub fn label_of(kind: &str) -> &'static str {\n    match kind {\n        \"word\" => pick(kind),\n        _ => \"other\",\n    }\n}",
    );
    let bodies = [
        "fn pick(_k: &str) -> &'static str {\n    r#\"\n\"x\"\n\"#\n}",
        "fn pick(_k: &str) -> &'static [u8] {\n    br#\"\n\"x\"\n\"#\n}",
        "fn pick(_k: &str) -> &'static str {\n    r##\"\n\"x\"\n\"##\n}",
        "async fn pick(_k: &str) -> &'static str {\n    \"x\"\n}",
        "fn pick(k: &str) -> &'static str {\n    \"x\";\n    return k;\n}",
        // A quoted line inside a block comment is comment text, not a tail.
        "fn pick(_k: &str) -> &'static str {\n    /*\n    \"x\"\n    */\n}",
        "fn pick(_k: &str) -> &'static str {\n    /*\n    \"alpha\"\n    */\n    const { \"beta\" }\n}",
    ];
    for body in bodies {
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            functions: vec![label.clone(), match_fn("pick", body)],
            ..Default::default()
        });
        let eval = root_eval(&index);
        assert!(
            super::super::helper_transfer::helper_return_value(
                &label,
                &inputs(&[("kind", "\"word\"")]),
                &eval,
            )
            .is_none(),
            "{body}"
        );
    }
}
