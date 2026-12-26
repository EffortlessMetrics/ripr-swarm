#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! The plan memo parses a masked text once per (text, source type): scan
//! counter at the real parse entry, through the production wrapper.

use super::*;

fn parses_during(run: impl FnOnce()) -> usize {
    let before = PLAN_PARSES.with(std::cell::Cell::get);
    run();
    PLAN_PARSES.with(std::cell::Cell::get) - before
}

#[test]
fn repeated_masking_of_one_body_parses_it_once() {
    // A unique body (the memo is process-wide) holding a template literal so
    // the parser-backed path runs.
    let body = "const label__repeat_once = `value ${1 / 2} /not-a-regex/`;\n";
    let mut first = String::new();
    let cold = parses_during(|| {
        first =
            crate::analysis::language::typescript::classifier::ts_mask_literals_and_comments(body)
    });
    assert!(cold > 0, "the first mask must parse the body");
    let mut again = Vec::new();
    let warm = parses_during(|| {
        for _ in 0..5 {
            again.push(
                crate::analysis::language::typescript::classifier::ts_mask_literals_and_comments(
                    body,
                ),
            );
        }
    });
    assert_eq!(warm, 0, "identical text must reuse the memoized plan");
    assert!(again.iter().all(|masked| *masked == first));
}

#[test]
fn distinct_text_and_source_type_do_not_share_a_plan() {
    let body = "const label__distinct = <div>{`x`}</div>;\n";
    let ts = parses_during(|| {
        prepare(body, Some(SourceType::ts()));
    });
    let tsx = parses_during(|| {
        prepare(body, Some(SourceType::tsx()));
    });
    assert!(ts > 0 && tsx > 0, "each source type parses on its own");
    let other = parses_during(|| {
        prepare("const label__distinct2 = `y`;\n", Some(SourceType::ts()));
    });
    assert!(other > 0, "different text parses on its own");
    for source_type in [SourceType::ts(), SourceType::tsx()] {
        assert_eq!(
            plan_for(body, Some(source_type)).as_deref(),
            plan_for_uncached(body, Some(source_type)).ok().as_ref(),
            "the memoized plan equals a fresh computation of the same key"
        );
    }
}

#[test]
fn rendered_children_reuse_the_expression_plan() {
    let text = r#"show(<b>é🪴's total {price(1)}</b>)"#;
    let helpers = [String::from("show")];
    let tsx = SourceType::tsx();
    prepare(text, Some(tsx));
    let warm = parses_during(|| {
        assert!(has_rendered_child_call(text, tsx, "price", &helpers));
        assert!(!has_rendered_child_call(text, tsx, "show", &helpers));
        assert!(!has_rendered_child_call(
            text,
            tsx,
            "price",
            &[String::from("other")]
        ));
    });
    assert_eq!(warm, 0);
}
