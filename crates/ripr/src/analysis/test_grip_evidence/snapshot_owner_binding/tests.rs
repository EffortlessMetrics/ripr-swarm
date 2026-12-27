#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::{
    BindingReach, assignment_targets, blank_literals_and_comments, statement_binding_verdict,
};

#[test]
fn reads_and_comparisons_are_not_assignments() {
    for read in [
        "if count == 0 {",
        "debug_assert!(count == 3);",
        "while count >= 1 {",
        "if count <= 1 {",
        "assert!(count != 4);",
        "match count { 1 => {",
    ] {
        assert!(assignment_targets(read).is_empty(), "{read}");
        assert!(
            statement_binding_verdict(
                read,
                read,
                "count",
                "make_count",
                super::BindingReach::DirectOwnerCall
            )
            .is_none(),
            "{read}"
        );
    }
}

#[test]
fn plain_and_compound_assignments_are_assignments() {
    for (write, target) in [
        ("count = 5;", "count"),
        ("count += 1;", "count"),
        ("count <<= 1;", "count"),
        ("*count = 2;", "*count"),
        ("record.count -= 1;", "record.count"),
    ] {
        assert_eq!(assignment_targets(write), [target], "{write}");
    }
    assert!(matches!(
        statement_binding_verdict(
            "count = 5;",
            "count = 5;",
            "count",
            "make_count",
            super::BindingReach::DirectOwnerCall
        ),
        Some(super::BindingVerdict::Withdrawn)
    ));
}

#[test]
fn pattern_binders_withdraw_and_wrapped_calls_are_not_the_owner_result() {
    for binder in [
        "if let Some(count) = pick() {",
        "for count in items {",
        "Some(count) => {",
        "let f = |count| count + 1;",
    ] {
        let verdict = statement_binding_verdict(
            binder,
            binder,
            "count",
            "make_count",
            super::BindingReach::DirectOwnerCall,
        );
        assert!(
            matches!(
                verdict,
                Some(super::BindingVerdict::Withdrawn | super::BindingVerdict::Scoped(false))
            ),
            "{binder}"
        );
    }
    assert!(BindingReach::DirectOwnerCall.matches_initializer(" make_count(2);", "make_count"));
    assert!(
        BindingReach::DirectOwnerCall.matches_initializer(" svc.make_count(2)?;", "make_count")
    );
    for other in [
        " make_count(2) == 3;",
        " unrelated(make_count(2));",
        " make_count(2).to_string();",
    ] {
        assert!(
            !BindingReach::DirectOwnerCall.matches_initializer(other, "make_count"),
            "{other}"
        );
    }
}

#[test]
fn bare_call_requires_the_complete_unqualified_owner_result() {
    let reach = BindingReach::BareOwnerCall;
    assert!(reach.matches_initializer("make_count(other(2));", "make_count"));
    for projected in [
        "svc.make_count(2)",
        "other::make_count(2)",
        "make_count(2)?",
        "make_count(2).unwrap()",
        "make_count(2).items % 2",
        "normalize(make_count(2))",
    ] {
        assert!(
            !reach.matches_initializer(projected, "make_count"),
            "{projected}"
        );
    }
}

#[test]
fn escaped_quote_char_literal_is_consumed_whole() {
    for source in [
        "f('\\'','a'); keep();",
        "f('\\'', 'a'); keep();",
        "f('\\n','a'); keep();",
    ] {
        let blanked = blank_literals_and_comments(source);
        assert!(!blanked.contains('\''), "{source} -> {blanked}");
        assert!(blanked.contains("keep();"), "{source} -> {blanked}");
    }
}

#[test]
fn literals_and_comments_are_blanked_across_lines_keeping_newlines() {
    let source =
        "a;\nlet n = \"x\n}\n\";\nlet r = r#\"{\n}\"#; // \"q\nlet c = '\"'; /* {\n} */ b;";
    let blanked = blank_literals_and_comments(source);
    assert_eq!(blanked.matches('\n').count(), source.matches('\n').count());
    assert!(
        !blanked.contains('{') && !blanked.contains('}'),
        "{blanked}"
    );
    assert!(blanked.contains("let n =") && blanked.contains("let c =") && blanked.contains("b;"));
}

#[test]
fn prefixed_raw_strings_and_nested_comments_are_blanked() {
    for source in [
        "let s = br\"\\\"; let count = other(); keep(); let t = br\"x\";",
        "let s = cr\"\\\"; let count = other(); keep(); let t = cr\"x\";",
        "let s = br#\"\\\"#; let count = other(); keep(); let t = br#\"x\"#;",
    ] {
        let blanked = blank_literals_and_comments(source);
        assert!(
            blanked.contains("let count = other();"),
            "{source} -> {blanked}"
        );
        assert!(blanked.contains("keep();"), "{source} -> {blanked}");
    }
    let blanked = blank_literals_and_comments("a; /* x /* y */ let count = z; */ b;");
    assert!(!blanked.contains("let count"), "{blanked}");
    assert!(
        blanked.contains("a;") && blanked.contains("b;"),
        "{blanked}"
    );
}

fn test_with(body: &str) -> crate::analysis::facts::TestSummary {
    crate::analysis::facts::TestSummary {
        name: "t".into(),
        file: std::path::PathBuf::from("t.rs"),
        start_line: 1,
        end_line: 1 + body.lines().count(),
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

/// The strict snapshot grader on `setup` followed by a snapshot of `x` on
/// its own last line.
fn strict(setup: &str) -> bool {
    let body = format!("{setup}\ninsta::assert_snapshot!(x);");
    let test = test_with(&body);
    let line = test.start_line + body.lines().count() - 1;
    let oracle = super::OracleFact {
        line,
        text: "insta::assert_snapshot!(x)".to_string(),
        kind: crate::domain::OracleKind::Snapshot,
        strength: crate::domain::OracleStrength::Medium,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    super::name_is_direct_owner_result(
        "x",
        "own",
        &oracle,
        &test,
        super::BindingReach::DirectOwnerCall,
    )
}

/// The same, with the assertion sharing its line with `prefix`.
fn strict_same_line(setup: &str, prefix: &str) -> bool {
    let body = format!("{setup}\n{prefix}insta::assert_snapshot!(x);");
    let test = test_with(&body);
    let line = test.start_line + body.lines().count() - 1;
    let oracle = super::OracleFact {
        line,
        text: "insta::assert_snapshot!(x)".to_string(),
        kind: crate::domain::OracleKind::Snapshot,
        strength: crate::domain::OracleStrength::Medium,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    super::name_is_direct_owner_result(
        "x",
        "own",
        &oracle,
        &test,
        super::BindingReach::DirectOwnerCall,
    )
}

#[test]
fn a_shadow_or_parameter_earlier_on_the_assertion_line_is_judged() {
    assert!(!strict_same_line("let x = own(2);", "let x = 7; "));
    assert!(!strict_same_line("let x = own(2);", "run(|x: usize| { "));
    assert!(!strict_same_line(
        "let x = own(2);",
        "if let Some(x) = p { "
    ));
    assert!(strict_same_line("let x = own(2);", ""));
    assert!(strict_same_line("let x = own(2);", "let y = 7; "));
    assert!(strict_same_line("let x = own(2);", "run(|y: usize| { "));
}

#[test]
fn a_shadow_in_a_callback_or_closure_body_is_judged_where_the_assertion_sits() {
    // The assertion is inside the block that rebinds the local.
    for shadowed in [
        "let x = own(2);\napply(|| {\n    let x = 2usize;",
        "let x = own(2);\nlet f = || {\n    let x = 2usize;",
        "let x = own(2);\nstd::thread::spawn(move || {\n    let x = 2usize;",
        "let x = own(2);\nlet fut = async {\n    let x = 2usize;",
        "let x = own(2);\nfoo({\n    let x = 2usize;",
        "let x = own(2);\nlet s = S { a: {\n    let x = 2usize;",
        "let x = own(2);\napply(|| {\n    if c {\n        let x = 2usize;",
        "let x = own(2);\napply(|| { let x = 2usize;",
        // An attribute does not hide the shadowing `let`.
        "let x = own(2);\n#[inline]\nlet x = 2usize;",
        // A closure or `if let` binder of the same name shadows inside the body.
        "let x = own(2);\nrun(|x| {",
        "let x = own(2);\nrun(a, |x| {\n    foo();",
        "let x = own(2);\nlet g = |x| {",
        "let x = own(2);\nitems.iter().for_each(|x| {",
        "let x = own(2);\nitems.iter().for_each(|(i, x)| {",
        "let x = own(2); run(|x| {",
        "let x = own(2);\nfoo(if let Some(x) = p {",
        "let x = own(2);\nlet r = if let Some(x) = p {",
        // `||` earlier in the header does not hide a later parameter list.
        "let x = own(2);\nrun(|| 1, |x| {",
        "let x = own(2);\nrun(a || b, |x| {",
        "let x = own(2);\nrun(move || (), |x| {",
        "let x = own(2);\nrun(|| {\n    foo();\n}, |x| {",
        "let x = own(2);\nrun(|| {\n    a || b;\n}, |x| {",
        "let x = own(2);\nlet r = foo(a || b, |x| {",
        "let x = own(2);\nrun(a, b || c,\n    |x|\n    {",
        // A bitwise or earlier in the header does not split the real `|x|`.
        "let x = own(2);\nrun(a | b, |x| {",
        "let x = own(2);\nrun(FLAG | M, move |x| {",
        "let x = own(2);\nlet r = foo(a | b, |x| -> u8 {",
        "let x = own(2);\nrun(|a| a | 1, |x| {",
        "let x = own(2);\nrun(a & b | c, |x| {",
        "let x = own(2);\nrun(a ^ b | c, |x| {",
        "let x = own(2);\nrun(f(a | b), |x| {",
        "let x = own(2);\nrun([a | b], |x| {",
        "let x = own(2);\nrun(a || b | c, |x| {",
        "let x = own(2);\nrun(a | b || c, |x| {",
        "let x = own(2);\nrun(a | b, c | d, e | f, |x| {",
        "let x = own(2);\nfoo(a, b | c,\n |x|\n {",
        // Struct patterns bind inside braces.
        "let x = own(2);\nif let Foo { x, .. } = foo() {",
        "let x = own(2);\nif let Foo { x } = foo() {",
        "let x = own(2);\nif let Some(Foo { x }) = foo() {",
        "let x = own(2);\nmatch p {\n    Foo { x } =>",
        "let x = own(2);\nmatch p {\n    Some(Foo { x }) => {",
        "let x = own(2);\nmatch p {\n    A => 1,\n    Foo { x } => {",
        "let x = own(2);\nfor Foo { x } in v {",
        "let x = own(2);\nrun(|Foo { x }| {",
        "let x = own(2);\nlet g = |Foo { x }| 1;",
        // The enclosing `let` binds the same name as the header binder.
        "let x = own(2);\nlet x = |x: usize| {",
        "let x = own(2);\nlet x = if let Some(x) = Some(2usize) {",
        // A statement still open at the assertion is judged too.
        "let x = own(2);\nrun(|x|",
        "let x = own(2);\nmatch p {\n    Some(x) =>",
        // A closure body or a borrow that rewrites the binding.
        "let mut x = own(2);\napply(|| { x = 2usize; });",
    ] {
        assert!(!strict(shadowed), "{shadowed}");
    }
    // Controls: the callback is closed before the snapshot, or binds
    // something else, so the owner binding is still the live `x`.
    for live in [
        "let x = own(2);\napply(|| {\n    let x = 2usize;\n});",
        "let x = own(2);\nlet f = || {\n    let x = 2usize;\n};",
        "let x = own(2);\napply(|| {\n    let y = 2usize;\n});",
        // A parameter of another name leaves the owner binding visible.
        "let x = own(2);\nrun(|y| {",
        "let x = own(2);\nrun(a, |y| {\n    foo();",
        "let x = own(2);\nfoo(if let Some(y) = p {",
        "let x = own(2);\nrun(|| 1, |y| {",
        "let x = own(2);\nlet z = |y: usize| {",
        // An unfinished `let x =` has not rebound `x` where its initializer runs.
        "let x = own(2);\nlet x =",
        "let x = own(2);\nlet x = foo(",
        "let x = own(2);\nif let Foo { y } = foo() {",
        "let x = own(2);\nmatch p {\n    Foo { y } => {",
        "let x = own(2);\nrun(a | b, |y| {",
        "let x = own(2);\nif FLAG {\n    foo();\n}\nlet y = 1;",
        "let x = own(2);\nrun(a || b, || {",
        "let x = own(2);\nrun(|| {\n    foo(x);\n});",
        "let x = own(2);\napply(|| {\n    if c {\n        let x = 2usize;\n    }\n});",
        "let x = own(2);",
    ] {
        assert!(strict(live), "{live}");
    }
}

#[test]
fn a_mutable_borrow_or_attribute_prefixed_shadow_withdraws_the_binding() {
    assert!(matches!(
        statement_binding_verdict(
            "std::mem::swap(&mut count, &mut other);",
            "std::mem::swap(&mut count, &mut other);",
            "count",
            "make_count",
            super::BindingReach::OwnerCallInInitializer
        ),
        Some(super::BindingVerdict::Withdrawn)
    ));
    for text in [
        "#[inline] let count = 1;",
        "#[inline]\n#[cfg(test)] let count = 1;",
    ] {
        assert!(
            matches!(
                statement_binding_verdict(
                    text,
                    text,
                    "count",
                    "make_count",
                    super::BindingReach::DirectOwnerCall
                ),
                Some(super::BindingVerdict::Scoped(false))
            ),
            "{text}"
        );
    }
}

/// Every binder shape of the local, in every placement, in both modes:
/// the cut falls where the binder is live, so the owner credit must go.
/// The same shapes over a fresh name keep it.
#[test]
fn a_generated_sweep_of_binder_shapes_and_placements_withholds_credit() {
    let shapes: &[&str] = &[
        "let {n} = |{n}|\n",
        "let {n} = (std::mem::replace(&mut {n}, 1),\n",
        "let {n} = |Foo::<u8> { {n} }| {\n",
        "let f = |Foo::<u8> { {n} }| {\n",
        "run(|Foo::<u8> { {n} }| {\n",
        "run(|module::Foo::<fn() -> u8> { {n} }| {\n",
        "run(|{n}| {\n",
        "run(a, |{n}| {\n",
        "run(a | b, |{n}| {\n",
        "run(|(i, {n})| {\n",
        "let g = |{n}| {\n",
        "let {n} = |{n}: usize| {\n",
        "let {n} = if let Some({n}) = p {\n",
        "foo(if let Some({n}) = p {\n",
        "if let Some({n}) = foo() {\n",
        "if let Foo { {n}, .. } = foo() {\n",
        "while let Some({n}) = it.next() {\n",
        "for {n} in v {\n",
        "for Foo { {n} } in v {\n",
        "match p {\n ({n}, y) => {\n",
        "match p {\n ({n}, y) =>\n",
        "match p {\n A => 1,\n ({n}, y) => {\n",
        "match (a, b) {\n ({n}, y) => {\n",
        "match p {\n ({n}, y)\n => {\n",
        "match p {\n ({n}, _) if c => {\n",
        "match p {\n (1, {n}) if f(1, 2) => {\n",
        "match p {\n Some(({n}, y)) => {\n",
        "match p {\n Foo({n}, y) => {\n",
        "match p {\n [{n}, y] => {\n",
        "match p {\n Foo { {n}, y } => {\n",
        "match p {\n Foo { {n}, .. } => {\n",
        "match p {\n Foo { {n}, y, } => {\n",
        "match p {\n Foo { ref {n}, .. } => {\n",
        "match p {\n Foo {\n a,\n {n},\n } => {\n",
        "match p {\n Foo {\n a,\n {n},\n } =>\n",
        "match p {\n Foo { {n} } if matches!({n}, 1) => {\n",
        "if c && let Some({n}) = foo() {\n",
        "if c && let Foo { {n} } = foo() {\n",
        "while c && let Some({n}) = it.next() {\n",
        "if c {\n} else if c && let Some({n}) = foo() {\n",
        "if c && let Some(a) = f() && let Some({n}) = g() {\n",
        "if let Some(a) = f() && let Foo { {n} } = g() {\n",
        "Foo { {n}, y } = foo();\n",
        "Foo { {n}: {n}, .. } = foo();\n",
        "Foo { y: {n}, .. } = foo();\n",
        "Foo({n}, y) = foo();\n",
        "Foo({n}, _) = foo();\n",
        "Some({n}) = foo();\n",
        "({n}, y) = foo();\n",
        "[{n}, y] = foo();\n",
        "{n} = 5;\n",
        "{n} += 5;\n",
        "{n}[0] = 5;\n",
        "{n}[0] += 5;\n",
        "{n}.f[0] = 5;\n",
        "(*{n}).y = 5;\n",
        "let t = std::mem::take(&mut {n});\n",
        "y = {n} = 5;\n",
        "y = ({n} += 1);\n",
        "y = foo({n} = 5);\n",
        "y = {n} += 1;\n",
        "y.f = {n} = 5;\n",
        "*y = {n} = 5;\n",
        "foo(y = 2, {n} = 5);\n",
        "bar(a == 1, y = 2, {n} = 5);\n",
        "let z = foo(y = 2, {n} = 5);\n",
        "let z = (y = 2, {n} = 5);\n",
        "let z = [y = 2, {n} = 5];\n",
        "let z = y = {n} = 5;\n",
        "let c = || y = {n} = 5;\n",
        "let c = || (y = 2, {n} = 5);\n",
        "addr_of_mut![{n}];\n",
        "addr_of_mut!{{n}};\n",
        "ptr::addr_of_mut!{{n}};\n",
        "for {n} in v {\n",
        "'a: for {n} in v {\n",
        "for (a, {n}) in v {\n",
        "let c = &mut {n};\n",
        "rebind!({n});\n",
        "crate::rebind!({n});\n",
        "rebind!{{n}}\n",
        "rebind![{n}];\n",
        "mylib::set!({n}, 5);\n",
        "foo(rebind!({n}));\n",
        "rebind ! ({n});\n",
        "assert_rebind!({n});\n",
        "my::assert_reset!({n});\n",
        "my::dbg!({n});\n",
        "r#dbg!({n});\n",
        "use foo::bump as dbg;\ndbg!({n});\n",
        "my ::dbg!({n});\n",
        "my::\ndbg!({n});\n",
        "my:: dbg!({n});\n",
        "my::/**/dbg!({n});\n",
        "my ::std::dbg!({n});\n",
        "use foo::bump as r#dbg;\ndbg!({n});\n",
        "use foo as std;\nstd::dbg!({n});\n",
        "use foo as insta;\ninsta::assert_snapshot!({n});\n",
        "use foo as expect_test;\nexpect_test::assert_snapshot!({n});\n",
        "extern crate foo as std;\nstd::dbg!({n});\n",
        "use foo as crate;\ndbg!({n});\n",
        "use foo as self;\ndbg!({n});\n",
        "use foo::*;\ndbg!({n});\n",
        "use foo::dbg;\ndbg!({n});\n",
        "expect!({n});\n",
        "crate::assert_eq!({n}, 1);\n",
        "for({n}) in v {\n",
        "for({n})in v {\n",
        "for(a, {n}) in v {\n",
        "for(a, {n})in v {\n",
        "for[{n}] in v {\n",
        "for&{n} in v {\n",
        "for &{n} in v {\n",
        "run(move |{n}| {\n",
        "run(move|{n}| {\n",
        "if(c) && let Some({n}) = foo() {\n",
        "while(c) && let Some({n}) = it.next() {\n",
        "match(p) {\n ({n}, y) => {\n",
        "let(a, {n}) = foo();\n",
        "let[a, {n}] = foo();\n",
        "fn f({n}: u8) {\n",
        "let (a, {n}) = foo();\n",
        "fn inner({n}: u8) {\n",
        "fn f({n}: u8) { ",
        "pub fn f<T>({n}: T) {\n",
        "async fn f({n}: u8) {\n",
        "unsafe fn f({n}: u8) {\n",
        "const fn f({n}: u8) {\n",
        "impl Foo {\n fn m({n}: u8) {\n",
        "trait T {\n fn m({n}: u8) {\n",
        "mod m {\n fn f({n}: u8) {\n",
        "fn f(({n}, y): (u8, u8)) {\n",
        "fn f(Foo { {n} }: Foo) {\n",
        "fn f(\n a: u8,\n {n}: u8,\n) {\n",
        "let mut inc = || {n} += 1;\n",
        "let c = || {n} = 5;\n",
        "let _r = || {n} = 5;\n",
        "let c = || *{n} = 5;\n",
        "let c = || {n}.f = 5;\n",
        "let y = ({n} += 1);\n",
        "let y = {n} = 5;\n",
        "let _ = c.then(|| {n} = 5);\n",
        "let y = foo({n} = 5,\n",
        "f(&mut r#{n});\n",
        "addr_of_mut!({n});\n",
        "my_macro! { let {n} = 5; }\n",
        "my_macro! { let {n} = 5;\n",
        "f(&mut ({n}));\n",
        "f(& mut {n});\n",
        "f(&raw mut {n});\n",
        "swap(&mut *{n}, &mut y);\n",
    ];
    let placements: &[&str] = &[
        "",
        "{\n",
        "if c {\n",
        "run(|| {\n",
        "let r = {\n",
        "unsafe {\n",
        "match p {\n _ => {\n",
    ];
    let modes: &[(&str, super::BindingReach)] = &[
        ("let x = own(2);\n", super::BindingReach::DirectOwnerCall),
        ("let x = own(2);\n", super::BindingReach::BareOwnerCall),
        (
            "let mut x = own(2);\n",
            super::BindingReach::OwnerCallInInitializer,
        ),
    ];
    let mut cases = 0;
    // Every space may be a newline, a tab, a CRLF or an empty comment.
    let spacings: [Option<&str>; 6] = [
        None,
        Some("\n"),
        Some("\t"),
        Some("\r\n"),
        Some("/**/"),
        // Tight: no space between a keyword and the punctuation after it.
        Some(""),
    ];
    for (setup, reach) in modes {
        for placement in placements {
            for shape in shapes {
                for spacing in spacings {
                    let build = |name: &str| {
                        let text = format!("{setup}{placement}{}", shape.replace("{n}", name));
                        let text = match spacing {
                            Some("") => {
                                let mut tight = text;
                                for keyword in
                                    ["for", "let", "if", "while", "match", "fn", "move", "in"]
                                {
                                    for next in ['(', '[', '&', '|'] {
                                        tight = tight.replace(
                                            &format!("{keyword} {next}"),
                                            &format!("{keyword}{next}"),
                                        );
                                    }
                                }
                                tight
                            }
                            Some(space) => text.replace(' ', space),
                            None => text,
                        };
                        match reach {
                            super::BindingReach::DirectOwnerCall
                            | super::BindingReach::WholeOwnerCall => {
                                blank_literals_and_comments(&text)
                            }
                            super::BindingReach::OwnerCallInInitializer
                            | super::BindingReach::BareOwnerCall => {
                                crate::analysis::extract::mask_comments_and_strings(&text)
                            }
                        }
                    };
                    let hit = build("x");
                    assert!(
                        !super::local_is_owner_result_before(&hit, "x", "own", *reach),
                        "binder must withdraw credit: {hit:?}"
                    );
                    let miss = build("q");
                    assert!(
                        super::local_is_owner_result_before(&miss, "x", "own", *reach),
                        "other name must keep credit: {miss:?}"
                    );
                    cases += 1;
                }
            }
        }
    }
    assert!(cases > 100, "{cases}");
}

#[test]
fn an_open_plain_let_keeps_the_previous_binding_but_not_a_binder_in_its_initializer() {
    for reach in [
        super::BindingReach::DirectOwnerCall,
        super::BindingReach::OwnerCallInInitializer,
    ] {
        assert!(super::local_is_owner_result_before(
            "let x = own(2);\nlet x =\n",
            "x",
            "own",
            reach
        ));
        assert!(!super::local_is_owner_result_before(
            "let x = own(2);\nlet x = |x|\n",
            "x",
            "own",
            reach
        ));
        for kept in [
            "let x = own(2);\nlet x = |Foo::<u8> { y }| {\n",
            "let x = own(2);\n#[inline]\nlet x =\n",
            "let x = own(2);\n#[inline] let x =\n",
            "let x = own(2);\n#[inline]\nlet x = {\n",
        ] {
            assert!(
                super::local_is_owner_result_before(kept, "x", "own", reach),
                "{kept:?}"
            );
        }
        assert!(!super::local_is_owner_result_before(
            "let x = own(2);\n#[inline]\nlet x = 5;\n",
            "x",
            "own",
            reach
        ));
    }
}

#[test]
fn a_binder_in_the_assertion_arguments_or_a_repeated_assertion_is_judged() {
    let strict_args = |args: &str| {
        let body = format!("let x = own(2);\ninsta::assert_snapshot!({args});");
        let test = test_with(&body);
        let oracle = super::OracleFact {
            line: test.start_line + 1,
            text: format!("insta::assert_snapshot!({args})"),
            kind: crate::domain::OracleKind::Snapshot,
            strength: crate::domain::OracleStrength::Medium,
            observed_tokens: Vec::new(),
            ok_value_observed: None,
        };
        super::snapshot_observes_owner_result("own", &oracle, &test)
    };
    assert!(strict_args("x"));
    assert!(strict_args("x, 1"));
    for args in [
        "{ let x = 7; x }",
        "match o { Some(x) => x, None => 0 }",
        "if let Some(x) = o { x } else { 0 }",
        "run(|x| x + 1)",
        "items.iter().map(|x| x * 2).sum::<u8>()",
        "{ x = 3; x }",
        "{ let\nx = 7; x }",
        "{ let/**/x = 7; x }",
        "{ y = x = 3; x }",
    ] {
        assert!(!strict_args(args), "{args}");
    }
    assert!(!strict_same_line(
        "let x = own(2);",
        "insta::assert_snapshot!(x); let x = 7; "
    ));
    assert!(!strict_same_line(
        "let x = own(2);",
        "insta::assert_snapshot!(x); run(|x| { "
    ));
    assert!(!strict_same_line(
        "let x = own(2);",
        "insta::assert_snapshot!(x); for x in v { "
    ));
    assert!(strict_same_line(
        "let x = own(2);",
        "insta::assert_snapshot!(x); let y = 7; "
    ));
    assert!(!strict_same_line("let x = own(2);", "fn f(x: u8) { "));
    // A macro defined elsewhere can rebind the local it is handed.
    assert!(!strict("let x = own(2);\nrebind!(x);"));
    assert!(!strict("let x = own(2);\nassert_rebind!(x);"));
    assert!(!strict("let x = own(2);\nmy::dbg!(x);"));
    assert!(!strict("let x = own(2);\nmy ::dbg!(x);"));
    assert!(!strict("let x = own(2);\nmy::\ndbg!(x);"));
    assert!(!strict("let x = own(2);\nmy:: dbg!(x);"));
    assert!(!strict("let x = own(2);\nmy::/**/dbg!(x);"));
    assert!(!strict("let x = own(2);\nmy ::std::dbg!(x);"));
    assert!(!strict(
        "let x = own(2);\nuse foo::bump as r#dbg;\ndbg!(x);"
    ));
    assert!(!strict("let x = own(2);\nuse foo as std;\nstd::dbg!(x);"));
    assert!(!strict(
        "let x = own(2);\nuse foo as insta;\ninsta::assert_snapshot!(x);"
    ));
    assert!(!strict(
        "let x = own(2);\nuse foo as expect_test;\nexpect_test::assert_snapshot!(x);"
    ));
    assert!(!strict(
        "let x = own(2);\nextern crate foo as std;\nstd::dbg!(x);"
    ));
    assert!(!strict("let x = own(2);\nuse foo as crate;\ndbg!(x);"));
    assert!(!strict("let x = own(2);\nuse foo as self;\ndbg!(x);"));
    assert!(!strict("let x = own(2);\nuse foo::*;\ndbg!(x);"));
    assert!(!strict("let x = own(2);\nuse foo::dbg;\ndbg!(x);"));
    assert!(strict("let x = own(2);\ninsta :: assert_snapshot!(x);"));
    assert!(strict("let x = own(2);\n::std::dbg!(x);"));
    assert!(strict("let x = own(2);\ncore::dbg!(x);"));
    assert!(strict(
        "let x = own(2);\nlet k = 3 as u8;\nassert_eq!(x, k);"
    ));
    assert!(strict("let x = own(2);\nassert_yaml_snapshot!(x);"));
    assert!(!strict("let x = own(2);\ncrate::rebind!{x}"));
    assert!(strict("let x = own(2);\nassert_eq!(x.len(), 1);"));
    assert!(strict("let x = own(2);\nrebind!(y);"));
}

#[test]
fn non_ascii_neighbours_do_not_make_another_identifier_the_local() {
    assert_eq!(super::free_identifiers("xé + éx + x"), ["xé", "éx", "x"]);
}

#[test]
fn a_macro_defined_in_the_test_withholds_credit() {
    for reach in [
        super::BindingReach::DirectOwnerCall,
        super::BindingReach::OwnerCallInInitializer,
    ] {
        let code = "let x = own(2);\nmacro_rules! m { ($n:ident) => { let $n = 5; }; }\nm!(x);\n";
        assert!(!super::local_is_owner_result_before(
            code, "x", "own", reach
        ));
        assert!(!super::local_is_owner_result_before(
            "let x = own(2);\nm!(x);\n",
            "x",
            "own",
            reach
        ));
        for read in [
            "let x = own(2);\ninsta::assert_snapshot!(x);\n",
            "let x = own(2);\nassert_yaml_snapshot!(x);\n",
            "let x = own(2);\ninsta :: assert_snapshot!(x);\n",
            "let x = own(2);\n::std::dbg!(x);\n",
            "let x = own(2);\ncore::dbg!(x);\n",
            "let x = own(2);\nlet k = 3 as u8;\nassert_eq!(x, k);\n",
            "let x = own(2);\nassert_debug_snapshot!(x);\n",
            "let x = own(2);\nstd::println!(\"{}\", x);\n",
            "let x = own(2);\n::std::dbg!(x);\n",
            "let x = own(2);\nexpect![[\"1\"]].assert_eq(&x);\n",
            "let x = own(2);\ninsta::with_settings!({description => \"d\"}, { let y = 1; });\n",
            "let x = own(2);\nassert_eq!(x, 1);\n",
            "let x = own(2);\nprintln!(\"{}\", x);\n",
            "let x = own(2);\nlet n = format!(\"{}\", x.len());\n",
            "let x = own(2);\nassert!(matches!(x, 1));\n",
            "let x = own(2);\ninsta::with_settings!({description => \"d\"}, {\n",
            "let x = own(2);\nrebind!(y);\n",
            "let x = own(2);\nlet ok = x != 3;\n",
        ] {
            assert!(
                super::local_is_owner_result_before(read, "x", "own", reach),
                "{read:?}"
            );
        }
        for rebind in [
            "let x = own(2);\nassert_rebind!(x);\n",
            "let x = own(2);\nmy::assert_reset!(x);\n",
            "let x = own(2);\nmy::dbg!(x);\n",
            "let x = own(2);\nr#dbg!(x);\n",
            "let x = own(2);\nuse foo::bump as dbg;\ndbg!(x);\n",
            "let x = own(2);\nmy ::dbg!(x);\n",
            "let x = own(2);\nmy::\ndbg!(x);\n",
            "let x = own(2);\nmy:: dbg!(x);\n",
            "let x = own(2);\nmy ::std::dbg!(x);\n",
            "let x = own(2);\nuse foo::bump as r#dbg;\ndbg!(x);\n",
            "let x = own(2);\nuse foo as std;\nstd::dbg!(x);\n",
            "let x = own(2);\nuse foo as insta;\ninsta::assert_snapshot!(x);\n",
            "let x = own(2);\nuse foo as expect_test;\nexpect_test::assert_snapshot!(x);\n",
            "let x = own(2);\nextern crate foo as std;\nstd::dbg!(x);\n",
            "let x = own(2);\nuse foo as crate;\ndbg!(x);\n",
            "let x = own(2);\nuse foo as self;\ndbg!(x);\n",
            "let x = own(2);\nuse foo::*;\ndbg!(x);\n",
            "let x = own(2);\nuse foo::dbg;\ndbg!(x);\n",
            "let x = own(2);\nexpect!(x);\n",
            "let x = own(2);\ncrate::assert_eq!(x, 1);\n",
            "let x = own(2);\nassert_yaml_snapshotx!(x);\n",
            "let x = own(2);\nrebind!(x);\n",
            "let x = own(2);\ncrate::rebind!(x);\n",
            "let x = own(2);\nrebind!{x}\n",
            "let x = own(2);\nrebind![x];\n",
            "let x = own(2);\nmylib::set!(x, 5);\n",
            "let x = own(2);\nfoo(rebind!(x));\n",
            "let x = own(2);\nrebind ! (x);\n",
            "let x = own(2);\nmacro m($n:ident) { let $n = 5; }\n",
        ] {
            assert!(
                !super::local_is_owner_result_before(rebind, "x", "own", reach),
                "{rebind:?}"
            );
        }
    }
}

#[test]
fn lifetimes_and_numeric_suffixes_are_not_locals() {
    assert_eq!(super::free_identifiers("f::<'x>(0xFF, 1e5, x)"), ["x"]);
}

#[test]
fn whole_json_value_reads_value_endings_and_collections_of_whole_results() {
    let bound = |name: &str| name == "c";
    for (operand, whole) in [
        ("own(2)", true),
        ("own(2).unwrap()", true),
        ("own(2).expect(\"ok\")", true),
        ("c.expect(\"ok\")", true),
        ("own(2).expect(\"ok\") % 2", false),
        ("own(2).expect(\"ok\", 1)", false),
        ("own(2)?", true),
        ("own(2).clone()", true),
        ("own(2).await?", true),
        ("&(own(2).unwrap())", true),
        ("c.unwrap()", true),
        ("c?", true),
        ("vec![own(2), own(3)]", true),
        ("vec![c, 1]", true),
        ("[own(2), true]", true),
        ("(own(2), c)", true),
        ("c.items", true),
        ("own(2).items", true),
        ("c.0.items", true),
        ("c.unwrap().items", true),
        ("c.items % 2", false),
        ("c.items.len()", false),
        ("d.items", false),
        ("(own(2) % 2).items", false),
        ("own(2).unwrap() % 2", false),
        ("own(2).len()", false),
        ("c.is_some()", false),
        ("vec![1, 2]", false),
        ("(own(2) % 2, 1)", false),
        ("vec![c.to_string()]", false),
        ("vec![own(2)][0]", false),
        ("d.unwrap()", false),
        ("other(own(2))", false),
    ] {
        assert_eq!(
            super::whole_json_value(operand, "own", &bound),
            whole,
            "{operand}"
        );
    }
}
