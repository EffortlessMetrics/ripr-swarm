use super::ChangeFacts;

/// A numeric edit (`n + 1` to `n + 2`): coercions may collapse, the
/// length moves.
const NUMERIC: ChangeFacts = ChangeFacts {
    length_may_be_kept: false,
    coercion_may_collapse: true,
};

fn lossy(actual: &str, owners: &[&str]) -> bool {
    super::exact_actual_is_lossy_around_owner(actual, owners, NUMERIC)
}

/// Review of #18386: each of these distinguishes `n + 1` from `n + 2` (or
/// is a member, index or mixed read some other guard owns), so it keeps
/// the prior reading.
#[test]
fn value_bearing_forms_are_not_lossy() {
    for actual in [
        "score(1)",
        "await score(1)",
        "(score(1))",
        "score(1)!",
        "score(1) as number",
        "score(1) satisfies number",
        "score<number>(1)",
        "ns.score(1)",
        "new Calc(1, 2).score(3)",
        "score(1).retries",
        "score(1)?.retries",
        "score(1)[0]",
        "score(1).other",
        "score",
        "score(h(1) > 2)",
        "[...score(1)]",
        "Array.from(score(1))",
        "JSON.stringify(score(1))",
        "String(score(1))",
        "String(score(1))[0]",
        "String(score(1)).charAt(0)",
        "Number(score(1))",
        "score(1).toString()",
        "score(1) === 2",
        "score(1) !== 3",
        "score(1) * 10",
        "score(1) + 0",
        "-score(1)",
        "score(1) + score(2)",
        "score(1).length",
        "score(1) ?? 0",
        "score(1) || 0",
        "ok && score(1)",
        "cond ? score(1) : 0",
        "typeof score === 'function' ? score(150) : 0",
        "typeof ns.score === 'function' ? ns.score(150) : 0",
        "f().retries || score(1)",
        "`${score(1)}`",
        "score(1\n",
    ] {
        assert!(!lossy(actual, &["score"]), "{actual}");
    }
}

#[test]
fn collapsing_projections_around_the_owner_are_lossy() {
    for actual in [
        "score(1) > 0",
        "score(1) >= 2",
        "0 < score(1)",
        "score(1) + 1 > 0",
        "(score(1) > 0)",
        "(await score(1)) > 0",
        "score(1) as number > 0",
        "Math.sign(score(1))",
        "Boolean(score(1))",
        "Number.isInteger(score(1))",
        "String(score(1)).length",
        "score(1).toString().length",
        "typeof score(1)",
        "typeof score",
        "!score(1)",
        "!!score(1)",
        "score(1) % 2",
        "score(1) ? 1 : 0",
        "score(1) && true",
        "[1, 2].includes(score(1))",
        "xs.has(score(1))",
        "score(1).includes('a')",
        "score(1) instanceof Error",
        "score(1) > 0 && score(2) > 0",
    ] {
        assert!(lossy(actual, &["score"]), "{actual}");
    }
}

#[test]
fn length_collapses_only_when_the_edit_may_keep_it() {
    let kept = ChangeFacts {
        length_may_be_kept: true,
        ..NUMERIC
    };
    let lossy_kept =
        |actual: &str| super::exact_actual_is_lossy_around_owner(actual, &["score"], kept);
    assert!(lossy_kept("score(1).length"));
    assert!(lossy_kept("score(1)?.length"));
    assert!(lossy_kept("score(1)!.length"));
    assert!(lossy_kept("score(1).size"));
    assert!(!lossy_kept("score(1)"));
    assert!(!lossy("score(1).length", &["score"]));
    assert!(!lossy("score(1).retries.length", &["score"]));
}

#[test]
fn an_initializer_is_read_to_its_statement_end() {
    use super::{initializer_extent as extent, initializer_is_lossy_around_owner as init};
    let lossy_init = |tail: &str| {
        let (rhs, complete) = extent(tail);
        init(rhs, complete, &["score"])
    };
    assert!(lossy_init(" score(1) > 0; expect(ok)"));
    assert!(lossy_init(" score(1)\n    > 0; expect(ok)"));
    assert!(lossy_init(" (score(1)\n > 0);"));
    assert!(lossy_init(" Math.sign(score(1)); expect(s)"));
    assert!(!lossy_init(" foo(score(1),\n 2); expect(ok)"));
    assert!(!lossy_init(" score(1).length;"));
    assert!(!lossy_init(" score(1) === 2;"));
    assert!(!lossy_init(" score(1\n"));
    assert!(!lossy_init(" await score(1)\n expect(ok)"));
    assert!(!lossy_init(" score(1);"));
    assert_eq!(extent(" 1\n expect(a)").0, " 1");
    // An unclosed initializer keeps the one-line extent, so a later owner
    // mention cannot widen the alias credit (graphite review of #18797).
    assert_eq!(
        extent(" foo(1\n expect(score(1)).toBe(2);"),
        (" foo(1", false)
    );
}

#[test]
fn a_boolean_coercion_of_a_boolean_value_is_lossless() {
    let boolean = ChangeFacts {
        coercion_may_collapse: false,
        ..NUMERIC
    };
    for actual in [
        "!score(1)",
        "!f().verbose",
        "score(1) ? 1 : 0",
        "Boolean(score(1))",
    ] {
        assert!(
            !super::exact_actual_is_lossy_around_owner(actual, &["score", "f"], boolean),
            "{actual}"
        );
    }
    assert!(super::exact_actual_is_lossy_around_owner(
        "typeof score(1)",
        &["score"],
        boolean
    ));
    let facts = |line: &str| super::change_facts(line, &[]).coercion_may_collapse;
    assert!(!facts("  return true;"));
    assert!(!facts("  return n > 1;"));
    assert!(!facts("  return !ready;"));
    assert!(facts("  return n > 1 ? a : b;"));
    assert!(facts("  return n + 2;"));
}

#[test]
fn length_may_be_kept_by_a_literal_swap_or_padding() {
    let kept = |line: &str| super::length_may_be_kept(line, &[]);
    assert!(kept("  return \"cd\";"));
    assert!(kept("  return [3, 4];"));
    assert!(kept("  return String(n + 1).padStart(2);"));
    assert!(!kept("  return id.slice(1)"));
    assert!(!kept("  return person?.nick ?? person?.name;"));
    assert!(!kept("  return { retries: { n: 5 }, verbose: false };"));
    assert!(!kept("  return n + 2;"));
}

#[test]
fn an_expression_without_the_owner_is_left_to_other_guards() {
    assert!(!lossy("other(1) > 0", &["score"]));
    assert!(!lossy("'score(1) > 0'", &["score"]));
}
