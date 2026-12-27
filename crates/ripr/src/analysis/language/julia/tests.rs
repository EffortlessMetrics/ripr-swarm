//! Verdict tests over small package and test sources.
//!
//! Expected verdicts are written from what Julia does, not from the reader.
//! The package-level cases in `fixtures/julia_preview` were also run in Julia.

use super::classify::{Analysis, ChangedLine, Report, Suite, Verdict, analyze};
use super::index::{SourceFile, SourceIndex};
use super::syntax;
use std::collections::BTreeMap;

fn parsed(path: &str, text: &str) -> Result<SourceFile, String> {
    let parsed = syntax::parse(text)?;
    Ok(SourceFile {
        path: path.to_string(),
        text: text.to_string(),
        root: parsed.root,
        damaged: parsed.damaged,
    })
}

/// Analyzes the source line marked `#!`, optionally with the text it replaced.
fn check(source: &str, tests: &[(&str, &str)], before: Option<&str>) -> Result<Analysis, String> {
    let line = source
        .lines()
        .position(|line| line.contains("#!"))
        .ok_or("no marked line")?;
    let source = format!("module P\n{}\nend\n", source.replace("#!", ""));
    let files = tests
        .iter()
        .map(|(path, text)| parsed(path, text))
        .collect::<Result<Vec<_>, _>>()?;
    let mut index = SourceIndex::build("P", vec![parsed("src/P.jl", &source)?]);
    index.add_test_types(&files);
    let suite = Suite {
        files,
        unread: Vec::new(),
    };
    let changed = BTreeMap::from([(
        "src/P.jl".to_string(),
        vec![ChangedLine {
            line: line + 2,
            before: before.map(str::to_string),
        }],
    )]);
    Ok(analyze(&index, &suite, &changed))
}

fn first(source: &str, tests: &str) -> Result<Report, String> {
    let tests = format!("using P\nusing Test\n{tests}\n");
    check(source, &[("test/runtests.jl", &tests)], None)?
        .reports
        .into_iter()
        .next()
        .ok_or_else(|| "no report for the marked line".to_string())
}

fn with_verdict(source: &str, tests: &str, verdict: Verdict) -> Result<Report, String> {
    let report = first(source, tests)?;
    if report.verdict == verdict {
        Ok(report)
    } else {
        Err(format!(
            "expected {verdict:?}, got {:?}: reach={} infect={} reveal={} limit={:?}",
            report.verdict, report.reach, report.infect, report.reveal, report.limit
        ))
    }
}

const STEP: &str = "export step\nstep(x::Real) = x >= 1 ? 10 : 20 #!";

#[test]
fn a_missed_equal_case_names_the_check_and_a_call_that_reaches_it() -> Result<(), String> {
    let report = with_verdict(
        STEP,
        "@test step(0) == 20\n@test step(5) == 10",
        Verdict::WeaklyExposed,
    )?;
    assert_eq!(
        report.missing.map(|(value, _)| value).as_deref(),
        Some("x == 1")
    );
    assert_eq!(
        report.suggestion.as_deref(),
        Some("@test step(1) == <expected value>")
    );
    Ok(())
}

#[test]
fn an_asserted_equal_case_is_exposed() -> Result<(), String> {
    with_verdict(STEP, "@test step(1) == 10", Verdict::Exposed)?;
    Ok(())
}

#[test]
fn a_type_check_at_the_equal_case_is_not_enough() -> Result<(), String> {
    let report = with_verdict(STEP, "@test step(1) isa Int", Verdict::WeaklyExposed)?;
    assert!(report.next_step.contains("Assert the value of `step(1)`"));
    Ok(())
}

#[test]
fn an_equal_case_without_an_assertion_is_unrevealed() -> Result<(), String> {
    with_verdict(STEP, "step(1)", Verdict::ReachableUnrevealed)?;
    Ok(())
}

const TWO_METHODS: &str =
    "export f\nf(x::Integer) = x > 3 ? 1 : 2 #!\nf(x::AbstractFloat) = x > 3 ? 1 : 2";

#[test]
fn a_call_that_selects_another_method_is_not_reach() -> Result<(), String> {
    let report = with_verdict(TWO_METHODS, "@test f(3.0) == 2", Verdict::NoStaticPath)?;
    assert!(
        report
            .other_methods
            .iter()
            .any(|m| m.contains("::AbstractFloat"))
    );
    with_verdict(TWO_METHODS, "@test f(3) == 2", Verdict::Exposed)?;
    Ok(())
}

#[test]
fn an_argument_of_unread_type_leaves_dispatch_unknown() -> Result<(), String> {
    with_verdict(TWO_METHODS, "@test f(load()) == 2", Verdict::StaticUnknown)?;
    Ok(())
}

#[test]
fn equal_type_parameters_prefer_the_method_that_demands_them() -> Result<(), String> {
    let source = "export g\ng(x::T, y::T) where {T<:Integer} = x > y ? 1 : 2 #!\ng(x::Integer, y::Integer) = g(promote(x, y)...)";
    with_verdict(source, "@test g(4, 4) == 2", Verdict::Exposed)?;
    // Mixed types enter through the fallback and are promoted.
    let report = with_verdict(source, "@test g(big(4), 9) == 2", Verdict::WeaklyExposed)?;
    assert!(report.related.iter().all(|r| !r.direct));
    Ok(())
}

#[test]
fn a_same_named_function_that_is_not_the_package_function_earns_nothing() -> Result<(), String> {
    // `step` is not exported here, so the test's `step` is something else.
    let source = "step(x::Real) = x >= 1 ? 10 : 20 #!";
    with_verdict(source, "@test step(1) == 10", Verdict::NoStaticPath)?;
    with_verdict(source, "@test P.step(1) == 10", Verdict::Exposed)?;
    with_verdict(
        source,
        "using P: step\n@test step(1) == 10",
        Verdict::Exposed,
    )?;
    with_verdict(
        source,
        "const Q = P\n@test Q.step(1) == 10",
        Verdict::Exposed,
    )?;
    Ok(())
}

#[test]
fn nested_testsets_loops_and_function_values_are_followed() -> Result<(), String> {
    with_verdict(
        STEP,
        "@testset \"a\" begin\n @testset \"b $T\" for T in (Int, Float64)\n  for (f, x) in ((step, T(0)), (step, T(1)))\n   @test f(x) == (x == 1 ? 10 : 20)\n  end\n end\nend",
        Verdict::Exposed,
    )?;
    Ok(())
}

#[test]
fn an_included_file_is_read_and_an_orphan_file_earns_no_credit() -> Result<(), String> {
    let entry = "using P\nusing Test\n@testset \"all\" begin\n include(\"a.jl\")\nend\n";
    let included = check(
        STEP,
        &[
            ("test/a.jl", "@test step(1) == 10\n"),
            ("test/runtests.jl", entry),
        ],
        None,
    )?;
    assert_eq!(
        included.reports.first().map(|r| r.verdict),
        Some(Verdict::Exposed)
    );
    let orphan = check(
        STEP,
        &[
            ("test/a.jl", "@test step(5) == 10\n"),
            ("test/orphan.jl", "@test step(1) == 10\n"),
            ("test/runtests.jl", entry),
        ],
        None,
    )?;
    // The orphan would cover the gap if something runs it: neither credit nor
    // a gap.
    assert_eq!(
        orphan.reports.first().map(|r| r.verdict),
        Some(Verdict::InfectionUnknown)
    );
    Ok(())
}

#[test]
fn a_test_item_is_a_registered_test() -> Result<(), String> {
    let run = check(
        STEP,
        &[
            (
                "test/items.jl",
                "@testitem \"edge\" begin\n @test step(1) == 10\nend\n",
            ),
            (
                "test/runtests.jl",
                "using TestItemRunner\n@run_package_tests\n",
            ),
        ],
        None,
    )?;
    assert_eq!(
        run.reports.first().map(|r| r.verdict),
        Some(Verdict::Exposed)
    );
    Ok(())
}

#[test]
fn inactive_and_shadowed_assertions_earn_no_credit() -> Result<(), String> {
    for test in [
        "@test_broken step(1) == 10",
        "@test_skip step(1) == 10",
        "@test step(1) == 10 broken=true",
        "@test step(1) == 10 skip=true",
        "macro test(x)\n nothing\nend\n@test step(1) == 10",
    ] {
        let report = first(STEP, test)?;
        assert_ne!(report.verdict, Verdict::Exposed, "{test}");
        assert_ne!(report.verdict, Verdict::WeaklyExposed, "{test}");
    }
    Ok(())
}

#[test]
fn expecting_a_method_error_reaches_no_method() -> Result<(), String> {
    let report = first(
        "export h\nh(x) = x > 1 ? 1 : 2 #!",
        "@test_throws MethodError h(1)",
    )?;
    assert_ne!(report.verdict, Verdict::Exposed);
    Ok(())
}

#[test]
fn a_throwing_guard_is_covered_only_at_its_edge() -> Result<(), String> {
    let source =
        "export k\nfunction k(n::Integer)\n n < 0 && throw(DomainError(n)) #!\n return n + 1\nend";
    with_verdict(
        source,
        "@test_throws DomainError k(-1)\n@test k(4) == 5",
        Verdict::WeaklyExposed,
    )?;
    with_verdict(source, "@test k(0) == 1", Verdict::Exposed)?;
    Ok(())
}

#[test]
fn an_equal_case_that_changes_nothing_is_not_a_gap() -> Result<(), String> {
    let larger = "export larger\nlarger(x::Real, y::Real) = x > y ? x : y #!";
    with_verdict(larger, "@test larger(1, 2) == 2", Verdict::InfectionUnknown)?;
    let same = "export s\ns(n::Integer) = n > 1 ? n * n : n #!";
    let report = with_verdict(
        same,
        "@test s(4) == 16\n@test s(0) == 0",
        Verdict::InfectionUnknown,
    )?;
    assert_eq!(report.missing, None);
    Ok(())
}

#[test]
fn not_a_number_is_never_the_equal_case() -> Result<(), String> {
    with_verdict(STEP, "@test step(NaN) == 20", Verdict::WeaklyExposed)?;
    Ok(())
}

const MEAN: &str =
    "export mean2\nfunction mean2(x::AbstractVector{<:Real})\n return sum(x) / length(x) #!\nend";

#[test]
fn smoke_and_shape_assertions_do_not_check_a_value() -> Result<(), String> {
    for test in [
        "@test isfinite(mean2([1.0, 2.0]))",
        "@test mean2([1.0, 2.0]) isa Float64",
        "@test typeof(mean2([1.0, 2.0])) == Float64",
        "@test size(mean2([1.0, 2.0])) == ()",
        "@test mean2([1.0, 2.0]) > 0",
        "@test isapprox(mean2([1.0, 2.0]), 1.5; atol=0.5)",
        "y = mean2([1.0, 2.0])\n@test isfinite(y)",
    ] {
        let report =
            with_verdict(MEAN, test, Verdict::WeaklyExposed).map_err(|e| format!("{test}: {e}"))?;
        assert!(report.missing.is_some(), "{test}");
    }
    Ok(())
}

#[test]
fn value_assertions_check_a_value() -> Result<(), String> {
    for test in [
        "@test mean2([1.0, 2.0]) == 1.5",
        "@test mean2([1.0, 2.0]) ≈ 1.5",
        "@test mean2([1.0, 2.0]) ≈ 1.5 atol=1e-6",
        "@test isapprox(mean2([1.0, 2.0]), 1.5; rtol=1e-6)",
        "@test isequal(@inferred(mean2([1.0, 2.0])), 1.5)",
        "y = mean2([1.0, 2.0])\n@test y isa Float64 && y == 1.5",
    ] {
        with_verdict(MEAN, test, Verdict::Exposed).map_err(|e| format!("{test}: {e}"))?;
    }
    Ok(())
}

#[test]
fn a_neutral_operand_hides_an_operator_change() -> Result<(), String> {
    let source = "export d\nd(a::Integer, b::Integer) = a * b #!";
    let run = |tests: &str| {
        let tests = format!("using P, Test\n{tests}\n");
        check(
            source,
            &[("test/runtests.jl", &tests)],
            Some("d(a::Integer, b::Integer) = a / b "),
        )
    };
    assert_eq!(
        run("@test d(7, 1) == 7")?
            .reports
            .first()
            .map(|r| r.verdict),
        Some(Verdict::InfectionUnknown)
    );
    assert_eq!(
        run("@test d(7, 2) == 14")?
            .reports
            .first()
            .map(|r| r.verdict),
        Some(Verdict::Exposed)
    );
    Ok(())
}

#[test]
fn an_unread_helper_leaves_the_value_unknown() -> Result<(), String> {
    with_verdict(
        MEAN,
        "@test close_enough(mean2([1.0, 2.0]), 1.5)",
        Verdict::InfectionUnknown,
    )?;
    Ok(())
}

#[test]
fn a_test_helper_function_is_followed() -> Result<(), String> {
    with_verdict(
        STEP,
        "function edge(f, x, want)\n @test f(x) == want\nend\nedge(step, 1, 10)",
        Verdict::Exposed,
    )?;
    Ok(())
}

#[test]
fn a_function_handed_to_unread_code_blocks_a_gap_claim() -> Result<(), String> {
    let report = with_verdict(
        STEP,
        "@test step(5) == 10\ncheck_all(step, 1:3)",
        Verdict::InfectionUnknown,
    )?;
    assert_eq!(report.missing, None);
    Ok(())
}

#[test]
fn a_reached_but_unasserted_edge_is_described_as_reached() -> Result<(), String> {
    let report = with_verdict(
        STEP,
        "for T in (Int, Float64)\n @test step(T(1)) isa Int\nend\ncheck_all(step, 1:3)",
        Verdict::InfectionUnknown,
    )?;
    assert!(
        report
            .infect
            .starts_with("`step(T(1))` makes `x` equal `1`")
    );
    assert_eq!(
        report.suggestion.as_deref(),
        Some("@test step(1) == <expected value>")
    );
    Ok(())
}

#[test]
fn generated_methods_are_unknown_whatever_the_tests_say() -> Result<(), String> {
    let source =
        "for f in (:sin, :cos)\n @eval $(Symbol(:my, f))(x::Real) = x <= 1 ? $f(x) : 0 #!\nend";
    with_verdict(source, "@test P.mysin(1) == sin(1)", Verdict::StaticUnknown)?;
    Ok(())
}

#[test]
fn a_generated_name_blocks_only_the_functions_it_could_be() -> Result<(), String> {
    let named =
        format!("{STEP}\nfor f in (:sin, :cos)\n @eval $(Symbol(:my_, f))(x::Real) = $f(x)\nend");
    with_verdict(&named, "@test step(5) == 10", Verdict::WeaklyExposed)?;
    let same = format!("{STEP}\nfor f in (:step, :cos)\n @eval $f(x::Integer) = 10\nend");
    let report = with_verdict(&same, "@test step(5) == 10", Verdict::NoStaticPath)?;
    assert!(!report.other_methods.is_empty());
    let any = format!("{STEP}\n@eval $(name_of(1))(x::Integer) = 10");
    with_verdict(&any, "@test step(5) == 10", Verdict::StaticUnknown)?;
    Ok(())
}

#[test]
fn an_operator_is_a_call() -> Result<(), String> {
    let source = "export ±\n±(x::Int, y::Int) = y > 2 ? (x - y, x + y) : (x, x) #!";
    with_verdict(source, "@test 5 ± 2 == (5, 5)", Verdict::Exposed)?;
    with_verdict(source, "@test 5 ± 4 == (1, 9)", Verdict::WeaklyExposed)?;
    // `∪` is another spelling of `union`.
    let source = "export Span\nstruct Span\n n::Int\nend\nBase.union(a::Span, b::Span) = pick(a.n, b.n) #!\npick(x, y) = x";
    let report = first(source, "@test (Span(1) ∪ Span(2)) == 1")?;
    assert_ne!(report.verdict, Verdict::NoStaticPath);
    Ok(())
}

#[test]
fn a_callable_object_is_never_called_unreached() -> Result<(), String> {
    for source in [
        "export Add\nstruct Add\n n::Int\nend\n(a::Add)(x::Real) = x > a.n ? 1 : 2 #!",
        "(::Type{C})(x::UInt32) where {C<:Real} = x > 1 ? 1 : 2 #!",
    ] {
        with_verdict(source, "@test Add(1)(2) == 1", Verdict::StaticUnknown)?;
    }
    Ok(())
}

#[test]
fn a_function_julia_calls_implicitly_is_never_called_unreached() -> Result<(), String> {
    let source = "export Bag\nstruct Bag\n n::Int\nend\nBase.iterate(b::Bag, i=1) = i > b.n ? nothing : (i, i + 1) #!";
    with_verdict(
        source,
        "@test collect(Bag(3)) == [1, 2, 3]",
        Verdict::StaticUnknown,
    )?;
    Ok(())
}

#[test]
fn an_edit_outside_a_function_or_in_a_signature_is_disclosed() -> Result<(), String> {
    for source in ["const LIMIT = 4 #!", "f(x::Integer) = 1 #!"] {
        let before = source
            .replace("Integer", "Real")
            .replace('4', "5")
            .replace(" #!", " ");
        let run = check(source, &[], Some(&before))?;
        assert!(run.reports.is_empty(), "{source}");
        assert_eq!(run.unmodelled.len(), 1, "{source}");
    }
    Ok(())
}

#[test]
fn a_comment_or_docstring_edit_is_silent() -> Result<(), String> {
    for source in ["f(x) = 1\n# note #!", "\"\"\"\nDocs. #!\n\"\"\"\nf(x) = 1"] {
        let run = check(source, &[], Some("old text"))?;
        assert!(
            run.reports.is_empty() && run.unmodelled.is_empty(),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn hostile_nesting_is_refused_before_the_parser_runs() {
    assert!(syntax::parse(&"[".repeat(40)).is_err());
    assert!(syntax::parse(&"(".repeat(100_000)).is_err());
    assert!(syntax::parse(&"if x\n".repeat(3_000)).is_err());
}

#[test]
fn a_byte_order_mark_does_not_move_spans() -> Result<(), String> {
    let parsed = syntax::parse("\u{feff}f(x) = 1")?;
    assert_eq!(parsed.root.span, 3..11);
    Ok(())
}

#[test]
fn shapes_other_julia_parsers_misread_are_read_correctly() -> Result<(), String> {
    // Each of these was silently misread by tree-sitter-julia (ADR 0030).
    let source = "export m\nm(i, n) = i + 1 < n ? 1 : 2 #!";
    with_verdict(
        source,
        "@test isa(m(1, 2), Int)\n@test m(1, 2)!=1",
        Verdict::WeaklyExposed,
    )?;
    with_verdict(source, "@test m(1, 2) ≈ 2.0 atol=1e-3", Verdict::Exposed)?;
    Ok(())
}

#[test]
fn numbers_at_the_edge_of_their_type_are_not_guessed() {
    use super::types::Ty;
    use super::value::{self, Num, Val};
    let num = |ty: &str, value: i128| Val::Num(Ty::of(ty), Num::Int(value));
    // `UInt8(200) + UInt8(100)` is 44 in Julia, not 300.
    let sum = value::arithmetic("+", &num("UInt8", 200), &num("UInt8", 100));
    assert!(matches!(sum, Some(Val::Typed(_))));
    assert!(matches!(
        value::convert(&Ty::of("UInt8"), &num("Int64", -1)),
        Val::Typed(_)
    ));
    assert!(matches!(
        value::convert(&Ty::of("UInt8"), &num("Int64", 7)),
        Val::Num(..)
    ));
    // A range too long to count is neither listed nor measured.
    let all = Val::Range(i128::MIN, i128::MAX);
    assert!(all.items(8).is_none());
    assert!(matches!(value::builtin("length", &[all]), Val::Unknown));
    assert_eq!(Val::Range(3, 2).items(8).map(|items| items.len()), Some(0));
}
