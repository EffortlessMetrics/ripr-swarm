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
    let masks_differ = {
        let a = prepare(body, Some(SourceType::ts()));
        let b = prepare(body, Some(SourceType::tsx()));
        (a.code, b.code)
    };
    assert_eq!(
        masks_differ,
        {
            let a = prepare(body, Some(SourceType::ts()));
            let b = prepare(body, Some(SourceType::tsx()));
            (a.code, b.code)
        },
        "memoized results equal the first computation"
    );
}
