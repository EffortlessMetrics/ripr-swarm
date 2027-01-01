//! Public-API controls for same-file `macro_rules!` test generators (#5334).
//!
//! A test written through a same-file macro reads like the same test
//! written by hand. Shapes the bounded expander refuses, and a generator
//! that is never invoked, add no test.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const GATE: &str = "pub fn gate(input: u32) -> bool {\n    input >= 10\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub fn gate(input: u32) -> bool {
-    input > 10
+    input >= 10
 }
";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(tests: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-macro-generated-tests-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"macro-generated-tests\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(
            root.join("src/lib.rs"),
            format!("{GATE}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}}}\n"),
        )
        .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), DIFF)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    /// The finding for the changed `input >= 10` predicate.
    fn predicate(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut predicates = output.findings.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == 2
        });
        match (predicates.next(), predicates.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!(
                "premise: exactly one predicate finding on line 2, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn state(stage: &impl std::fmt::Debug) -> String {
    format!("{stage:?}")
}

const GENERATOR: &str = "    macro_rules! gate_case {\n        ($name:ident, $input:expr, $want:expr) => {\n            #[test]\n            fn $name() {\n                assert_eq!(gate($input), $want);\n            }\n        };\n    }\n\n";

#[test]
fn a_macro_generated_test_reads_like_the_hand_written_test() -> Result<(), String> {
    let hand_written = TempRepo::create(
        "    #[test]\n    fn nine_is_closed() {\n        assert_eq!(gate(9), false);\n    }\n\n    #[test]\n    fn ten_is_open() {\n        assert_eq!(gate(10), true);\n    }\n",
    )?
    .predicate()?;
    assert_eq!(
        hand_written.class,
        ExposureClass::Exposed,
        "premise: the hand-written boundary tests expose the predicate: {hand_written:?}"
    );

    let generated = TempRepo::create(&format!(
        "{GENERATOR}    gate_case!(nine_is_closed, 9, false);\n    gate_case!(ten_is_open, 10, true);\n"
    ))?
    .predicate()?;
    assert_eq!(state(&generated.ripr.reach.state), "Yes", "{generated:?}");
    assert_eq!(generated.class, hand_written.class, "{generated:?}");
    let mut names: Vec<_> = generated
        .related_tests
        .iter()
        .map(|test| (test.name.as_str(), test.line))
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec![("nine_is_closed", 18), ("ten_is_open", 19)],
        "generated tests point at their invocations: {generated:?}"
    );
    Ok(())
}

/// The cost of one generated test must not grow with their number: before
/// #21249's repair 1,000 of them took over a minute in a release build.
#[test]
fn a_file_of_many_generated_tests_is_read_in_bounded_time() -> Result<(), String> {
    for (generator, name, label) in [
        (GENERATOR, "gate_case", ["", "", ""]),
        (LABELLED, "gate_labelled", ["input = ", "want = ", ","]),
    ] {
        let [input, want, end] = label;
        let mut tests = generator.to_string();
        for at in 0..1000 {
            let value = at % 9;
            tests.push_str(&format!(
                "    {name}!(below_{at}, {input}{value}, {want}false{end});\n"
            ));
        }
        tests.push_str(&format!(
            "    {name}!(ten_is_open, {input}10, {want}true{end});\n"
        ));
        let repo = TempRepo::create(&tests)?;
        let started = std::time::Instant::now();
        let finding = repo.predicate()?;
        let taken = started.elapsed();
        assert_eq!(finding.class, ExposureClass::Exposed, "{name}");
        assert!(taken.as_secs() < 60, "{name}: {taken:?}");
    }
    Ok(())
}

const LABELLED: &str = "    macro_rules! gate_labelled {\n        ($name:ident, input = $input:literal, want = $want:expr,) => {\n            #[test]\n            fn $name() {\n                assert_eq!(gate($input), $want);\n            }\n        };\n    }\n\n";

/// #21249: axum's `test!(root, uri = "/", expected = Some(""),)`.
#[test]
fn a_test_generated_from_labelled_arguments_reads_like_the_hand_written_test() -> Result<(), String>
{
    let cases = |ten: &str| {
        format!(
            "{LABELLED}    gate_labelled!(nine, input = 9, want = false,);\n    gate_labelled!(\n        ten,\n        {ten},\n    );\n"
        )
    };
    let read = TempRepo::create(&cases("input = 10, want = true"))?.predicate()?;
    assert_eq!(read.class, ExposureClass::Exposed, "{read:?}");
    let mut names: Vec<_> = read
        .related_tests
        .iter()
        .map(|test| (test.name.as_str(), test.line))
        .collect();
    names.sort_unstable();
    assert_eq!(names, vec![("nine", 18), ("ten", 19)], "{read:?}");

    // Another label does not match the arm, so nothing tests the boundary.
    let other = TempRepo::create(&cases("given = 10, want = true"))?.predicate()?;
    assert_ne!(other.class, ExposureClass::Exposed, "{other:?}");
    Ok(())
}

/// #21380: a closure in the macro's body binds a name no call resolves
/// through, so the calls beside it are read. A test that binds the owner's own
/// name earns nothing for a call of that name.
#[test]
fn a_closure_in_the_generated_body_hides_only_the_name_it_binds() -> Result<(), String> {
    let cases = |body: &str| {
        let generator = GENERATOR.replace("assert_eq!(gate($input), $want);", body);
        format!("{generator}    gate_case!(nine, 9, false);\n    gate_case!(ten, 10, true);\n")
    };
    let read = TempRepo::create(&cases(
        "assert_eq!([$input].map(|value| value.to_string()).len(), 1); assert_eq!(gate($input), $want);",
    ))?
    .predicate()?;
    assert_eq!(state(&read.ripr.reach.state), "Yes", "{read:?}");
    let hidden = TempRepo::create(&cases(
        "assert_eq!([is_open].map(|gate: fn(u32) -> bool| gate($input)), [$want]);",
    ))?
    .predicate()?;
    assert_ne!(hidden.class, ExposureClass::Exposed, "{hidden:?}");
    Ok(())
}

/// #21380: a generated test that calls a local of the owner's name is no test
/// of the owner, whatever binds the local.
#[test]
fn a_generated_test_that_calls_a_local_of_the_owners_name_earns_nothing() -> Result<(), String> {
    for generator in [GENERATOR, LABELLED] {
        for body in [
            "for gate in [|_: u32| true] { assert_eq!(gate($input), $want); }",
            "(|gate: fn(u32) -> bool| assert_eq!(gate($input), $want))(|_| true);",
        ] {
            let call = if generator == LABELLED {
                "gate_labelled!(ten, input = 10, want = true,);"
            } else {
                "gate_case!(ten, 10, true);"
            };
            let generator = generator.replace("assert_eq!(gate($input), $want);", body);
            let read = TempRepo::create(&format!("{generator}    {call}\n"))?.predicate()?;
            assert!(
                read.related_tests.iter().all(|test| test.relation_reason
                    == Some(ripr::domain::RelationReason::WeakTokenSubstring)),
                "{call} {body}: {read:?}"
            );
            assert_ne!(read.class, ExposureClass::Exposed, "{call} {body}");
        }
    }
    Ok(())
}

const TABLE: &str = "    macro_rules! gate_table {\n        ($($name:ident($input:expr, $want:expr))*) => {\n            $(\n                #[test]\n                fn $name() {\n                    assert_eq!(gate($input), $want);\n                }\n            )*\n        };\n    }\n\n";

#[test]
fn a_table_generated_test_reads_like_the_hand_written_test() -> Result<(), String> {
    let generated = TempRepo::create(&format!(
        "{TABLE}    gate_table! {{\n        nine_is_closed(9, false)\n        ten_is_open(10, true)\n    }}\n"
    ))?
    .predicate()?;
    assert_eq!(state(&generated.ripr.reach.state), "Yes", "{generated:?}");
    assert_eq!(generated.class, ExposureClass::Exposed, "{generated:?}");
    let mut names: Vec<_> = generated
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec!["nine_is_closed", "ten_is_open"],
        "{generated:?}"
    );

    // Rows that never reach the edge read like the same hand-written
    // tests: reached, but nothing at the boundary.
    let far = TempRepo::create(&format!(
        "{TABLE}    gate_table! {{\n        zero(0, false)\n        far(50, true)\n    }}\n"
    ))?
    .predicate()?;
    assert_eq!(state(&far.ripr.reach.state), "Yes", "{far:?}");
    assert_ne!(far.class, ExposureClass::Exposed, "{far:?}");
    Ok(())
}

#[test]
fn a_table_the_expander_cannot_split_exactly_adds_no_test() -> Result<(), String> {
    for rows in [
        // A leftover token after the last row.
        "nine_is_closed(9, false) ten_is_open(10, true) +",
        // A row whose group has the wrong number of arguments.
        "nine_is_closed(9) ten_is_open(10, true)",
    ] {
        let refused =
            TempRepo::create(&format!("{TABLE}    gate_table! {{ {rows} }}\n"))?.predicate()?;
        assert!(refused.related_tests.is_empty(), "{rows}: {refused:?}");
        assert_ne!(
            state(&refused.ripr.reach.state),
            "Yes",
            "{rows}: {refused:?}"
        );
    }
    Ok(())
}

#[test]
fn an_arrow_between_row_elements_reads_like_the_hand_written_test() -> Result<(), String> {
    let generated = TempRepo::create(
        "    macro_rules! gate_cases {\n        ($($name:ident: $input:expr => $want:expr),*) => {\n            $( #[test] fn $name() { assert_eq!(gate($input), $want); } )*\n        };\n    }\n\n    gate_cases!(nine_is_closed: 9 => false, ten_is_open: 10 => true);\n",
    )?
    .predicate()?;
    assert_eq!(state(&generated.ripr.reach.state), "Yes", "{generated:?}");
    assert_eq!(generated.class, ExposureClass::Exposed, "{generated:?}");
    let mut names: Vec<_> = generated
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec!["nine_is_closed", "ten_is_open"],
        "{generated:?}"
    );
    Ok(())
}

#[test]
fn an_optional_trailing_separator_keeps_the_table_tests_related() -> Result<(), String> {
    // #20304: `$(,)?` after the repetition related none of the tests.
    let table = |matcher: &str, body: &str, rows: &str| {
        format!(
            "    macro_rules! gate_cases {{\n        ({matcher}) => {{\n            $( #[test] fn $name() {{ {body} }} )*\n        }};\n    }}\n\n    gate_cases!({rows});\n"
        )
    };
    let arrow = "$($name:ident: $input:expr => $want:expr),* $(,)?";
    let comma = "$($name:ident, $input:expr, $want:expr);* $(;)?";
    let calls = "assert_eq!(gate($input), $want);";
    for (matcher, rows) in [
        (arrow, "nine_is_closed: 9 => false, ten_is_open: 10 => true"),
        (
            arrow,
            "nine_is_closed: 9 => false, ten_is_open: 10 => true,",
        ),
        (comma, "nine_is_closed, 9, false; ten_is_open, 10, true;"),
    ] {
        let finding = TempRepo::create(&table(matcher, calls, rows))?.predicate()?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{rows}: {finding:?}");
        assert_eq!(finding.related_tests.len(), 2, "{rows}: {finding:?}");
    }

    // A row away from the edge reaches the owner and notices nothing.
    let far = TempRepo::create(&table(arrow, calls, "far: 50 => true,"))?.predicate()?;
    assert_eq!(state(&far.ripr.reach.state), "Yes", "{far:?}");
    assert_ne!(far.class, ExposureClass::Exposed, "{far:?}");

    // A generated test that never calls the owner reaches nothing.
    let other = TempRepo::create(&table(
        arrow,
        "assert_eq!($input > 9, $want);",
        "ten_is_open: 10 => true,",
    ))?
    .predicate()?;
    assert_eq!(other.class, ExposureClass::NoStaticPath, "{other:?}");
    Ok(())
}

#[test]
fn a_fused_punct_token_is_one_tt_so_the_arrow_row_adds_no_test() -> Result<(), String> {
    // rustc binds `::` as one `$t:tt`, so the required `:` is absent and the
    // fallback arm emits nothing: no test exists to be credited.
    let table = |separator: &str| {
        format!(
            "    macro_rules! gate_cases {{\n        ($($name:ident $t:tt : => ($input:expr, $want:expr))*) => {{\n            $( #[test] fn $name() {{ assert_eq!(gate($input), $want); }} )*\n        }};\n        ($($tail:tt)*) => {{}};\n    }}\n\n    gate_cases! {{ nine_is_closed {separator} => (9, false) ten_is_open {separator} => (10, true) }}\n"
        )
    };
    let fused = TempRepo::create(&table("::"))?.predicate()?;
    assert!(fused.related_tests.is_empty(), "{fused:?}");
    assert_ne!(state(&fused.ripr.reach.state), "Yes", "{fused:?}");

    // Separate `: :` puncts are two tokens: the same table does generate.
    let spaced = TempRepo::create(&table(": :"))?.predicate()?;
    assert_eq!(state(&spaced.ripr.reach.state), "Yes", "{spaced:?}");
    assert_eq!(spaced.related_tests.len(), 2, "{spaced:?}");
    Ok(())
}

#[test]
fn a_literal_colon_and_a_fused_double_colon_are_different_tokens() -> Result<(), String> {
    // rustc cannot match a literal `:` against the `::` token, nor a matcher
    // `::` against `: :`, so the fallback arm emits nothing in both.
    let table = |matcher: &str, rows: &str| {
        format!(
            "    macro_rules! gate_cases {{\n        ($({matcher} => ($input:expr, $want:expr))*) => {{\n            $( #[test] fn $name() {{ assert_eq!(gate($input), $want); }} )*\n        }};\n        ($($tail:tt)*) => {{}};\n    }}\n\n    gate_cases! {{ {rows} }}\n"
        )
    };
    for (matcher, rows) in [
        (
            "$name:ident : $t:tt",
            "nine_is_closed :: => (9, false) ten_is_open :: => (10, true)",
        ),
        (
            "$name:ident ::",
            "nine_is_closed : : => (9, false) ten_is_open : : => (10, true)",
        ),
    ] {
        let refused = TempRepo::create(&table(matcher, rows))?.predicate()?;
        assert!(refused.related_tests.is_empty(), "{matcher}: {refused:?}");
        assert_ne!(
            state(&refused.ripr.reach.state),
            "Yes",
            "{matcher}: {refused:?}"
        );
    }
    Ok(())
}

#[test]
fn an_arrow_transcriber_with_its_own_scope_adds_no_test() -> Result<(), String> {
    // The generated test calls `decoy::gate`, never the changed `gate`, so
    // crediting it would credit a different function.
    let decoy = TempRepo::create(
        "    macro_rules! gate_cases {\n        ($($name:ident => ($input:expr, $want:expr))*) => {\n            $( mod decoy { pub fn gate(_: u32) -> bool { true } } #[test] fn $name() { assert_eq!(decoy::gate($input), $want); } )*\n        };\n    }\n\n    gate_cases! { ten_is_open => (10, true) }\n",
    )?
    .predicate()?;
    assert!(decoy.related_tests.is_empty(), "{decoy:?}");
    assert_ne!(state(&decoy.ripr.reach.state), "Yes", "{decoy:?}");
    Ok(())
}

#[test]
fn a_scope_keyword_supplied_by_a_row_token_adds_no_test() -> Result<(), String> {
    // `$kind:tt` brings the second `fn` (or a `mod`) in from the invocation, so
    // the authored body alone looks scope-free.
    for (label, body) in [
        (
            "a second fn",
            "    macro_rules! gate_cases {\n        ($($kind:tt $name:ident => ($input:expr, $want:expr))*) => {\n            $( $kind gate(_: u32) -> bool { true } #[test] fn $name() { assert_eq!(gate($input), $want); } )*\n        };\n    }\n\n    gate_cases! { fn ten_is_open => (10, true) }\n",
        ),
        (
            "a module",
            "    macro_rules! gate_cases {\n        ($($scope:tt $name:ident => ($input:expr, $want:expr))*) => {\n            $( $scope $name { #[test] fn ten_is_open() { assert_eq!(crate::gate($input), $want); } } )*\n        };\n    }\n\n    gate_cases! { mod ten => (10, true) }\n",
        ),
    ] {
        let predicate = TempRepo::create(body)?.predicate()?;
        assert!(predicate.related_tests.is_empty(), "{label}: {predicate:?}");
        assert_ne!(
            state(&predicate.ripr.reach.state),
            "Yes",
            "{label}: {predicate:?}"
        );
    }
    Ok(())
}

#[test]
fn a_local_binding_in_an_arrow_row_adds_no_test() -> Result<(), String> {
    // A `let` or `static` named like the owner makes the generated assertion
    // call the local callable, never the changed `gate`.
    for (label, body) in [
        (
            "a let closure",
            "    macro_rules! gate_cases {\n        ($($name:ident => ($input:expr, $want:expr))*) => {\n            $( #[test] fn $name() { let gate = |_: u32| true; assert_eq!(gate($input), $want); } )*\n        };\n    }\n\n    gate_cases! { ten_is_open => (10, true) }\n",
        ),
        (
            "a for pattern",
            "    struct Decoy;\n    impl Decoy {\n        #[allow(non_snake_case)]\n        fn Gate(_: u32) -> bool { true }\n    }\n    macro_rules! gate_cases {\n        ($($name:ident => ($input:expr, $want:expr))*) => {\n            $( #[test] fn $name() { for gate in [Decoy::Gate] { assert_eq!(gate($input), $want); } } )*\n        };\n    }\n\n    gate_cases! { ten_is_open => (10, true) }\n",
        ),
        (
            "a static supplied by a tt",
            "    type G = fn(u32) -> bool;\n    macro_rules! gate_cases {\n        ($($kind:tt $name:ident => ($input:expr, $want:expr))*) => {\n            $( $kind gate: G = |_| true; #[test] fn $name() { assert_eq!(gate($input), $want); } )*\n        };\n    }\n\n    gate_cases! { static ten_is_open => (10, true) }\n",
        ),
    ] {
        let predicate = TempRepo::create(body)?.predicate()?;
        assert!(predicate.related_tests.is_empty(), "{label}: {predicate:?}");
        assert_ne!(
            state(&predicate.ripr.reach.state),
            "Yes",
            "{label}: {predicate:?}"
        );
    }
    Ok(())
}

#[test]
fn a_macro_from_another_module_in_an_arrow_row_adds_no_test() -> Result<(), String> {
    // `shadow!` is defined outside this file and may expand to a block-local
    // `fn gate`, so the row text alone cannot show which `gate` is called.
    let body = "    macro_rules! gate_cases {\n        ($($name:ident => ($input:expr, $want:expr))*) => {\n            $( #[test] fn $name() { shadow!(); assert_eq!(gate($input), $want); } )*\n        };\n    }\n\n    gate_cases! { ten_is_open => (10, true) }\n";
    let predicate = TempRepo::create(body)?.predicate()?;
    assert!(predicate.related_tests.is_empty(), "{predicate:?}");
    assert_ne!(state(&predicate.ripr.reach.state), "Yes", "{predicate:?}");
    Ok(())
}

#[test]
fn an_item_position_macro_beside_an_arrow_test_adds_no_test() -> Result<(), String> {
    // The sibling invocation may expand to a `fn gate` the test then calls.
    let body = "    macro_rules! gate_cases {\n        ($($name:ident => ($input:expr, $want:expr))*) => {\n            $( crate::debug_assert_eq!(); #[test] fn $name() { assert_eq!(gate($input), $want); } )*\n        };\n    }\n\n    gate_cases! { ten_is_open => (10, true) }\n";
    let predicate = TempRepo::create(body)?.predicate()?;
    assert!(predicate.related_tests.is_empty(), "{predicate:?}");
    assert_ne!(state(&predicate.ripr.reach.state), "Yes", "{predicate:?}");
    Ok(())
}

#[test]
fn string_content_in_an_arrow_row_does_not_hide_the_test() -> Result<(), String> {
    // #18979: a string literal's content is data. `"ten!"` invokes no macro,
    // `"let us"` binds nothing and `"a|b"` is no closure, whether the body
    // spells the string or a row passes it in.
    for (label, body) in [
        (
            "a string in the transcriber",
            "    macro_rules! gate_cases {\n        ($($name:ident: $input:expr => $want:expr),*) => {\n            $( #[test] fn $name() { assert_eq!(gate($input), $want, \"open! let us use a|b for it\"); } )*\n        };\n    }\n\n    gate_cases!(nine_is_closed: 9 => false, ten_is_open: 10 => true);\n",
        ),
        (
            "a string passed to a one-row generator",
            "    macro_rules! gate_case {\n        ($name:ident: $input:expr => $want:expr, $why:expr) => {\n            #[test] fn $name() { assert_eq!(gate($input), $want, \"{}\", $why); }\n        };\n    }\n\n    gate_case!(nine_is_closed: 9 => false, \"closed!\");\n    gate_case!(ten_is_open: 10 => true, \"let it match a|b\");\n",
        ),
        (
            "a string passed by the row",
            "    macro_rules! gate_cases {\n        ($($name:ident: $input:expr => $want:expr, $why:expr);*) => {\n            $( #[test] fn $name() { assert_eq!(gate($input), $want, \"{}\", $why); } )*\n        };\n    }\n\n    gate_cases!(nine_is_closed: 9 => false, \"closed!\"; ten_is_open: 10 => true, \"let it match a|b\");\n",
        ),
    ] {
        let generated = TempRepo::create(body)?.predicate()?;
        assert_eq!(
            state(&generated.ripr.reach.state),
            "Yes",
            "{label}: {generated:?}"
        );
        assert_eq!(
            generated.class,
            ExposureClass::Exposed,
            "{label}: {generated:?}"
        );
        let mut names: Vec<_> = generated
            .related_tests
            .iter()
            .map(|test| test.name.as_str())
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            vec!["nine_is_closed", "ten_is_open"],
            "{label}: {generated:?}"
        );
    }
    Ok(())
}

#[test]
fn a_scope_word_beside_a_string_in_an_arrow_row_still_adds_no_test() -> Result<(), String> {
    // The string is skipped; the `let` and the foreign macro next to it are
    // still read, and so is a macro name the string sits inside.
    for (label, body) in [
        (
            "a let closure beside a string",
            "    macro_rules! gate_cases {\n        ($($name:ident => ($input:expr, $want:expr))*) => {\n            $( #[test] fn $name() { let gate = |_: u32| true; assert_eq!(gate($input), $want, \"open!\"); } )*\n        };\n    }\n\n    gate_cases! { ten_is_open => (10, true) }\n",
        ),
        (
            "a foreign macro taking a string",
            "    macro_rules! gate_cases {\n        ($($name:ident => ($input:expr, $want:expr))*) => {\n            $( #[test] fn $name() { shadow!(\"open\"); assert_eq!(gate($input), $want); } )*\n        };\n    }\n\n    gate_cases! { ten_is_open => (10, true) }\n",
        ),
    ] {
        let predicate = TempRepo::create(body)?.predicate()?;
        assert!(predicate.related_tests.is_empty(), "{label}: {predicate:?}");
        assert_ne!(
            state(&predicate.ripr.reach.state),
            "Yes",
            "{label}: {predicate:?}"
        );
    }
    Ok(())
}

#[test]
fn an_uninvoked_generator_adds_no_test() -> Result<(), String> {
    let uninvoked = TempRepo::create(GENERATOR)?.predicate()?;
    assert!(uninvoked.related_tests.is_empty(), "{uninvoked:?}");
    assert_ne!(state(&uninvoked.ripr.reach.state), "Yes", "{uninvoked:?}");
    Ok(())
}

#[test]
fn a_macro_generated_closure_callback_test_is_indexed_and_keeps_the_macro_limit()
-> Result<(), String> {
    let hand_written = TempRepo::create(
        "    #[test]\n    fn ten_is_open() {\n        let check = |open: bool| assert_eq!(open, true);\n        check(gate(10));\n    }\n",
    )?
    .predicate()?;
    assert_ne!(
        state(&hand_written.ripr.reach.state),
        "No",
        "premise: the hand-written twin reaches gate: {hand_written:?}"
    );

    let generated = TempRepo::create(&format!(
        "{GENERATOR}    macro_rules! boundary_case {{\n        ($name:ident, $input:expr, |$open:ident| $body:block) => {{\n            #[test]\n            fn $name() {{\n                let check = |$open: bool| $body;\n                check(gate($input));\n            }}\n        }};\n    }}\n\n    boundary_case!(ten_is_open, 10, |open| {{\n        assert_eq!(open, true);\n    }});\n"
    ))?
    .predicate()?;
    assert_eq!(generated.class, hand_written.class, "{generated:?}");
    assert_eq!(
        state(&generated.ripr.reach.state),
        state(&hand_written.ripr.reach.state),
        "{generated:?}"
    );
    assert!(
        generated
            .related_tests
            .iter()
            .any(|test| test.name == "ten_is_open"),
        "{generated:?}"
    );
    // The macro-reach limit stays until return-value oracle pairing lands
    // (#6649): indexing alone must not turn the abstention into a gap.
    assert!(generated.static_limit_kind.is_some(), "{generated:?}");
    Ok(())
}

#[test]
fn a_deferred_assertion_in_a_generated_test_is_refused_like_a_hand_written_one()
-> Result<(), String> {
    // The closure is never called, so its assertion never runs.
    let hand_written = TempRepo::create(
        "    #[test]\n    fn nine_is_closed() {\n        let _check = || assert_eq!(gate(9), false);\n    }\n\n    #[test]\n    fn ten_is_open() {\n        let _check = || assert_eq!(gate(10), true);\n    }\n",
    )?
    .predicate()?;
    assert_ne!(
        hand_written.class,
        ExposureClass::Exposed,
        "premise: an uncalled closure's assertion is not credited: {hand_written:?}"
    );

    let generated = TempRepo::create(
        "    macro_rules! gate_case {\n        ($name:ident, $input:expr, $want:expr) => {\n            #[test]\n            fn $name() {\n                let _check = || assert_eq!(gate($input), $want);\n            }\n        };\n    }\n\n    gate_case!(nine_is_closed, 9, false);\n    gate_case!(ten_is_open, 10, true);\n",
    )?
    .predicate()?;
    assert_eq!(state(&generated.ripr.reach.state), "Yes", "{generated:?}");
    assert_eq!(generated.class, hand_written.class, "{generated:?}");
    Ok(())
}

#[test]
fn a_shadowing_let_in_a_generated_test_reads_like_the_hand_written_one() -> Result<(), String> {
    // The local closure, not the changed function, is what the test calls.
    let hand_written = TempRepo::create(
        "    #[test]\n    fn nine_is_closed() {\n        let gate = |_: u32| false;\n        assert_eq!(gate(9), false);\n    }\n\n    #[test]\n    fn ten_is_open() {\n        let gate = |_: u32| false;\n        assert_eq!(gate(10), false);\n    }\n",
    )?
    .predicate()?;

    let generated = TempRepo::create(
        "    macro_rules! gate_case {\n        ($name:ident, $input:expr, $want:expr) => {\n            #[test]\n            fn $name() {\n                let gate = |_: u32| false;\n                assert_eq!(gate($input), $want);\n            }\n        };\n    }\n\n    gate_case!(nine_is_closed, 9, false);\n    gate_case!(ten_is_open, 10, false);\n",
    )?
    .predicate()?;
    // Parity, not a verdict on shadowing: the generated test must read
    // exactly as the hand-written one does, whatever that reading is.
    assert_eq!(generated.class, hand_written.class, "{generated:?}");
    assert_eq!(
        state(&generated.ripr.reach.state),
        state(&hand_written.ripr.reach.state),
        "{generated:?}"
    );
    let names = |finding: &Finding| {
        let mut names: Vec<_> = finding
            .related_tests
            .iter()
            .map(|test| test.name.clone())
            .collect();
        names.sort_unstable();
        names
    };
    assert_eq!(names(&generated), names(&hand_written), "{generated:?}");
    Ok(())
}

/// Exposure rank used only to assert "never stronger than the twin":
/// `Exposed` is strongest, `NoStaticPath` is weakest.
fn exposure_rank(class: &ExposureClass) -> u8 {
    match class {
        ExposureClass::Exposed => 6,
        ExposureClass::WeaklyExposed => 5,
        ExposureClass::ReachableUnrevealed => 4,
        ExposureClass::InfectionUnknown | ExposureClass::PropagationUnknown => 3,
        ExposureClass::StaticUnknown => 2,
        ExposureClass::NoStaticPath => 1,
    }
}

const SIMPLE_GENERATOR: &str = "    macro_rules! gc {\n        ($n:ident) => {\n            #[test]\n            fn $n() {\n                assert_eq!(gate(10), true);\n            }\n        };\n    }\n\n";

/// Wrapped-versus-twin generator shadowing repros for #9967: a local non-test
/// `fn` named like the callee is invisible to the isolated expansion.
fn generator_shadow_cases() -> [(&'static str, String, String); 3] {
    [
        (
            "sibling fn in the same expansion",
            "    macro_rules! gc {\n        ($n:ident) => {\n            fn gate(_input: u32) -> bool {\n                true\n            }\n            #[test]\n            fn $n() {\n                assert_eq!(gate(10), true);\n            }\n        };\n    }\n\n    gc!(boundary);\n"
                .to_string(),
            format!("{SHADOW_FN}{GATE_TEST}"),
        ),
        (
            "module-level fn beside the invocation",
            format!("{SIMPLE_GENERATOR}{SHADOW_FN}    gc!(boundary);\n"),
            format!("{SHADOW_FN}{GATE_TEST}"),
        ),
        (
            "second identity invocation declares the fn",
            format!("{SIMPLE_GENERATOR}{IDENTITY}    gc!(boundary);\n    suite! {{\n{SHADOW_FN}    }}\n"),
            format!("{SHADOW_FN}{GATE_TEST}"),
        ),
    ]
}

#[test]
fn a_local_fn_shadowing_the_callee_never_promotes_a_generated_test() -> Result<(), String> {
    // Healthy simple generator still exposes the predicate: a blanket refusal
    // of every generator would pass the three shadow cases and miss this.
    let healthy =
        TempRepo::create(&format!("{SIMPLE_GENERATOR}    gc!(boundary);\n"))?.predicate()?;
    assert_eq!(
        healthy.class,
        ExposureClass::Exposed,
        "healthy generator control must stay exposed: {healthy:?}"
    );
    assert_eq!(
        healthy
            .related_tests
            .iter()
            .map(|test| test.name.as_str())
            .collect::<Vec<_>>(),
        vec!["boundary"],
        "{healthy:?}"
    );

    let mut failures = Vec::new();
    for (label, wrapped_source, twin_source) in generator_shadow_cases() {
        let twin = TempRepo::create(&twin_source)?.predicate()?;
        let wrapped = TempRepo::create(&wrapped_source)?.predicate()?;
        if twin.class != ExposureClass::StaticUnknown {
            failures.push(format!(
                "{label}: twin {:?}, expected StaticUnknown",
                twin.class
            ));
        }
        // Register nothing: the isolated expansion must not invent a related
        // test that is stronger than the hand-written twin.
        if !wrapped.related_tests.is_empty() {
            failures.push(format!(
                "{label}: wrapped related_tests {:?}, expected none",
                wrapped
                    .related_tests
                    .iter()
                    .map(|test| test.name.as_str())
                    .collect::<Vec<_>>()
            ));
        }
        if exposure_rank(&wrapped.class) > exposure_rank(&twin.class) {
            failures.push(format!(
                "{label}: wrapped {:?} is stronger than twin {:?}",
                wrapped.class, twin.class
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn a_cfg_gated_invocation_adds_no_test() -> Result<(), String> {
    let gated = TempRepo::create(&format!(
        "{GENERATOR}    #[cfg(any())]\n    gate_case!(nine_is_closed, 9, false);\n"
    ))?
    .predicate()?;
    assert!(gated.related_tests.is_empty(), "{gated:?}");
    assert_ne!(gated.class, ExposureClass::Exposed, "{gated:?}");
    Ok(())
}

const IDENTITY: &str = "    macro_rules! suite {\n        ($($t:tt)*) => { $($t)* };\n    }\n\n";
const SUITE_BODY: &str = "        #[test]\n        fn nine_is_closed() {\n            assert_eq!(gate(9), false);\n        }\n\n        #[test]\n        fn ten_is_open() {\n            assert_eq!(gate(10), true);\n        }\n";

#[test]
fn literal_tests_in_an_identity_macro_read_like_the_hand_written_tests() -> Result<(), String> {
    let hand_written = TempRepo::create(
        "    #[test]\n    fn nine_is_closed() {\n        assert_eq!(gate(9), false);\n    }\n\n    #[test]\n    fn ten_is_open() {\n        assert_eq!(gate(10), true);\n    }\n",
    )?
    .predicate()?;
    assert_eq!(
        hand_written.class,
        ExposureClass::Exposed,
        "{hand_written:?}"
    );

    let wrapped =
        TempRepo::create(&format!("{IDENTITY}    suite! {{\n{SUITE_BODY}    }}\n"))?.predicate()?;
    assert_eq!(state(&wrapped.ripr.reach.state), "Yes", "{wrapped:?}");
    assert_eq!(wrapped.class, hand_written.class, "{wrapped:?}");
    let mut names: Vec<_> = wrapped
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, vec!["nine_is_closed", "ten_is_open"], "{wrapped:?}");
    Ok(())
}

#[test]
fn literal_tests_in_a_macro_that_is_not_the_identity_add_no_test() -> Result<(), String> {
    // Controls for the same tokens: a macro that drops them, a macro
    // defined in another file (here: not defined at all), and a gated
    // invocation each leave the tests unindexed.
    let cases = [
        "    macro_rules! suite {\n        ($($t:tt)*) => {};\n    }\n\n    suite! {\n".to_string()
            + SUITE_BODY
            + "    }\n",
        "    other_suite! {\n".to_string() + SUITE_BODY + "    }\n",
        format!("{IDENTITY}    #[cfg(any())]\n    suite! {{\n{SUITE_BODY}    }}\n"),
    ];
    for tests in cases {
        let finding = TempRepo::create(&tests)?.predicate()?;
        assert!(finding.related_tests.is_empty(), "{tests}\n{finding:?}");
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}\n{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn a_function_local_weak_alias_in_a_wrapped_test_is_never_stronger_than_by_hand()
-> Result<(), String> {
    // `assert_eq` is rebound to a weak helper inside the test body. By hand
    // the rebinding is visible; wrapped, it must not let the exemption turn
    // the call into a recognized strong oracle.
    let weak = "    #[macro_export]\n    macro_rules! weak {\n        ($left:expr, $right:expr) => {\n            let _ = ($left, $right);\n        };\n    }\n\n";
    let body = "fn weak_alias() {\n            use crate::weak as assert_eq;\n            assert_eq!(gate(10), true);\n        }\n";
    let hand_written = TempRepo::create(&format!("{weak}    #[test]\n    {body}"))?.predicate()?;
    let wrapped = TempRepo::create(&format!(
        "{IDENTITY}{weak}    suite! {{\n        #[test]\n        {body}    }}\n"
    ))?
    .predicate()?;
    for finding in [&hand_written, &wrapped] {
        assert!(
            !matches!(
                finding.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            ),
            "{finding:?}"
        );
    }
    assert_eq!(
        hand_written.class,
        ExposureClass::ReachableUnrevealed,
        "{hand_written:?}"
    );
    // Fail closed: never stronger than the hand-written twin.
    assert!(
        matches!(
            wrapped.class,
            ExposureClass::ReachableUnrevealed | ExposureClass::StaticUnknown
        ),
        "{wrapped:?}"
    );
    Ok(())
}

#[test]
fn an_import_alias_after_the_identity_definition_adds_no_test() -> Result<(), String> {
    // `use other::real as suite;` rebinds the name after the definition, so
    // the later invocation is not provably the identity.
    let cases = [
        format!("{IDENTITY}    use other::real as suite;\n    suite! {{\n{SUITE_BODY}    }}\n"),
        format!(
            "{IDENTITY}    mod inner {{\n        use other::real as suite;\n        suite! {{\n{SUITE_BODY}        }}\n    }}\n"
        ),
    ];
    for tests in cases {
        let finding = TempRepo::create(&tests)?.predicate()?;
        assert!(finding.related_tests.is_empty(), "{tests}\n{finding:?}");
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{tests}\n{finding:?}"
        );
    }
    Ok(())
}

const SHADOW_FN: &str = "    fn gate(_input: u32) -> bool {\n        true\n    }\n\n";
const GATE_TEST: &str =
    "    #[test]\n    fn ten_is_open() {\n        assert_eq!(gate(10), true);\n    }\n";

/// Wrapped-versus-twin shadowing repros: (label, wrapped source, hand-written
/// twin source). The twin is the same items with the `suite!` wrapper removed.
fn shadow_cases() -> Vec<(&'static str, String, String)> {
    let mk = "    macro_rules! mk {\n        () => {\n            fn gate(_input: u32) -> bool {\n                true\n            }\n        };\n    }\n\n";
    let helper_call =
        "    #[test]\n    fn ten_is_open() {\n        assert_eq!(helper::gate(10), true);\n    }\n";
    let helper = "    mod helper {\n        pub fn gate(_input: u32) -> bool {\n            true\n        }\n    }\n\n";
    let second = "    macro_rules! second {\n        ($($i:item)*) => { $($i)* };\n    }\n\n";
    let both = format!("{IDENTITY}{second}");
    let wrap = |body: &str| format!("{IDENTITY}    suite! {{\n{body}    }}\n");
    vec![
        (
            "sibling fn in the same suite",
            wrap(&format!("{SHADOW_FN}{GATE_TEST}")),
            format!("{SHADOW_FN}{GATE_TEST}"),
        ),
        (
            "module-level fn beside the suite",
            format!("{IDENTITY}{SHADOW_FN}    suite! {{\n{GATE_TEST}    }}\n"),
            format!("{SHADOW_FN}{GATE_TEST}"),
        ),
        (
            "second suite declares the fn",
            format!(
                "{IDENTITY}    suite! {{\n{SHADOW_FN}    }}\n    suite! {{\n{GATE_TEST}    }}\n"
            ),
            format!("{SHADOW_FN}{GATE_TEST}"),
        ),
        (
            "fn in an enclosing module reached through use super::*",
            format!(
                "{IDENTITY}    mod outer {{\n        fn gate(_input: u32) -> bool {{\n            true\n        }}\n\n        mod inner {{\n            use super::*;\n\n            suite! {{\n{GATE_TEST}            }}\n        }}\n    }}\n"
            ),
            format!(
                "    mod outer {{\n        fn gate(_input: u32) -> bool {{\n            true\n        }}\n\n        mod inner {{\n            use super::*;\n\n{GATE_TEST}        }}\n    }}\n"
            ),
        ),
        (
            "named import of a sibling-module fn",
            format!(
                "{IDENTITY}{helper}    use helper::gate;\n\n    suite! {{\n{GATE_TEST}    }}\n"
            ),
            format!("{helper}    use helper::gate;\n\n{GATE_TEST}"),
        ),
        (
            "fn generated by another item macro",
            format!("{IDENTITY}{mk}    mk!();\n\n    suite! {{\n{GATE_TEST}    }}\n"),
            format!("{mk}    mk!();\n\n{GATE_TEST}"),
        ),
        (
            "item macro invoked after the suite",
            format!("{IDENTITY}{mk}    suite! {{\n{GATE_TEST}    }}\n\n    mk!();\n"),
            format!("{mk}{GATE_TEST}\n    mk!();\n"),
        ),
        (
            "attributed item emitted beside the test",
            wrap(&format!("    #[shadow]\n    fn decoy() {{}}\n{GATE_TEST}")),
            format!("    #[shadow]\n    fn decoy() {{}}\n{GATE_TEST}"),
        ),
        (
            "attributed item in a separate sibling call",
            format!(
                "{both}    suite! {{\n{GATE_TEST}    }}\n    second! {{\n    #[shadow]\n    fn decoy() {{}}\n    }}\n"
            ),
            format!("{GATE_TEST}\n    #[shadow]\n    fn decoy() {{}}\n"),
        ),
        (
            "raw-identifier fn in a sibling call",
            format!(
                "{both}    suite! {{\n{GATE_TEST}    }}\n    second! {{\n    fn r#gate(_input: u32) -> bool {{\n        true\n    }}\n    }}\n"
            ),
            format!("{GATE_TEST}\n    fn r#gate(_input: u32) -> bool {{\n        true\n    }}\n"),
        ),
        (
            "test fn named like the callee in a sibling call",
            format!(
                "{both}    suite! {{\n{GATE_TEST}    }}\n    second! {{\n    #[test]\n    fn gate() {{}}\n    }}\n"
            ),
            format!("{GATE_TEST}\n    #[test]\n    fn gate() {{}}\n"),
        ),
        (
            "hand-written test fn named like the callee, called",
            format!("{IDENTITY}    #[test]\n    fn gate() {{}}\n    suite! {{\n    #[test]\n    fn ten_is_open() {{\n        let _n = 10;\n        assert_eq!(gate(), ());\n    }}\n    }}\n"),
            "    #[test]\n    fn gate() {}\n    #[test]\n    fn ten_is_open() {\n        let _n = 10;\n        assert_eq!(gate(), ());\n    }\n".to_string(),
        ),
        (
            "hand-written test fn named like the callee, referenced",
            format!("{IDENTITY}    #[test]\n    fn gate() {{}}\n    suite! {{\n    #[test]\n    fn ten_is_open() {{\n        let _x = gate;\n        assert_eq!(10u32 >= 10, true);\n    }}\n    }}\n"),
            "    #[test]\n    fn gate() {}\n    #[test]\n    fn ten_is_open() {\n        let _x = gate;\n        assert_eq!(10u32 >= 10, true);\n    }\n".to_string(),
        ),
        (
            "fn in a different identity macro after the suite",
            format!("{both}    suite! {{\n{GATE_TEST}    }}\n    second! {{\n{SHADOW_FN}    }}\n"),
            format!("{GATE_TEST}\n{SHADOW_FN}"),
        ),
        (
            "module in a different identity macro under a qualified call",
            format!("{both}    suite! {{\n{helper_call}    }}\n    second! {{\n{helper}    }}\n"),
            format!("{helper_call}\n{helper}"),
        ),
        (
            "fn in a nested invocation of the same identity macro",
            format!(
                "{IDENTITY}    suite! {{\n{GATE_TEST}    }}\n    suite! {{\n        suite! {{\n{SHADOW_FN}        }}\n    }}\n"
            ),
            format!("{GATE_TEST}\n{SHADOW_FN}"),
        ),
        (
            "fn in a nested invocation of a different identity macro",
            format!(
                "{both}    suite! {{\n{GATE_TEST}    }}\n    second! {{\n        second! {{\n{SHADOW_FN}        }}\n    }}\n"
            ),
            format!("{GATE_TEST}\n{SHADOW_FN}"),
        ),
        (
            "alias to a non-identity macro under an identity name",
            format!(
                "{IDENTITY}{mk}    use mk as second;\n    mod unrelated {{\n        macro_rules! second {{\n            ($($i:item)*) => {{ $($i)* }};\n        }}\n    }}\n\n    suite! {{\n{GATE_TEST}    }}\n    second!();\n"
            ),
            format!("{mk}{GATE_TEST}\n    mk!();\n"),
        ),
        (
            "path-qualified call into a local module",
            format!("{IDENTITY}{helper}    suite! {{\n{helper_call}    }}\n"),
            format!("{helper}{helper_call}"),
        ),
    ]
}

#[test]
fn a_binding_that_could_shadow_the_callee_never_promotes_a_wrapped_test() -> Result<(), String> {
    // Every wrapped form is refused (no test indexed, NoStaticPath). The
    // hand-written twin's own class is pinned too, so a change on either side
    // is visible; the wrapped class must never be stronger than it.
    let expected_twin = [
        ExposureClass::StaticUnknown,
        ExposureClass::StaticUnknown,
        ExposureClass::StaticUnknown,
        ExposureClass::StaticUnknown,
        ExposureClass::NoStaticPath,
        // `mk!()` emits a local `fn gate` beside the twin's test, so its bare
        // `gate(10)` may call that item, not the owner: no exact credit (#14087).
        ExposureClass::WeaklyExposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::Exposed,
        ExposureClass::Exposed,
        // `fn r#gate` beside the twin's test is the same name as `gate` (#7021), so
        // its bare `gate(10)` may call that item, not the owner: no exact credit,
        // like the plain `fn gate` rows at the top of this list.
        ExposureClass::StaticUnknown,
        ExposureClass::InfectionUnknown,
        ExposureClass::InfectionUnknown,
        // The twin's test mentions the owner only as a value (`let _x = gate;`),
        // which withholds the gap (RIPR-SPEC-0240, #9442).
        ExposureClass::StaticUnknown,
        ExposureClass::StaticUnknown,
        ExposureClass::NoStaticPath,
        ExposureClass::StaticUnknown,
        ExposureClass::StaticUnknown,
        // The alias case also invokes `mk!()` beside the test (#14087).
        ExposureClass::WeaklyExposed,
        ExposureClass::NoStaticPath,
    ];
    let cases = shadow_cases();
    assert_eq!(cases.len(), expected_twin.len());
    let mut failures = Vec::new();
    for ((label, wrapped_source, twin_source), twin_class) in cases.into_iter().zip(expected_twin) {
        let twin = TempRepo::create(&twin_source)?.predicate()?;
        let wrapped = TempRepo::create(&wrapped_source)?.predicate()?;
        // A hand-written module-level test fn named like the callee is a real
        // indexed test of its own; the wrapped suite must index nothing of its
        // own and must not be stronger than the twin.
        let wrapped_bad = if label.starts_with("hand-written test fn") {
            wrapped.class != ExposureClass::InfectionUnknown
                || wrapped
                    .related_tests
                    .iter()
                    .any(|test| test.name == "ten_is_open")
        } else {
            wrapped.class != ExposureClass::NoStaticPath || !wrapped.related_tests.is_empty()
        };
        if twin.class != twin_class || wrapped_bad {
            failures.push(format!(
                "{label}: wrapped {:?} (tests {}) twin {:?}, expected twin {twin_class:?}",
                wrapped.class,
                wrapped.related_tests.len(),
                twin.class
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// heck's one-row generator (#18064): `$name:ident : $input:expr => $want:expr`
/// with no repetition, invoked once per test.
#[test]
fn a_one_row_colon_arrow_generator_reads_like_the_hand_written_test() -> Result<(), String> {
    let generated = TempRepo::create(
        "    macro_rules! gate_case {\n        ($name:ident : $input:expr => $want:expr) => {\n            #[test]\n            fn $name() {\n                assert_eq!(gate($input), $want)\n            }\n        };\n    }\n\n    gate_case!(nine_is_closed: 9 => false);\n    gate_case!(ten_is_open: 10 => true);\n",
    )?
    .predicate()?;
    assert_eq!(state(&generated.ripr.reach.state), "Yes", "{generated:?}");
    assert_eq!(generated.class, ExposureClass::Exposed, "{generated:?}");
    let mut names: Vec<_> = generated
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        vec!["nine_is_closed", "ten_is_open"],
        "{generated:?}"
    );

    // The same generator with a body that binds a name is refused, as for an
    // arrow-row table: no test is added.
    let refused = TempRepo::create(
        "    macro_rules! gate_case {\n        ($name:ident : $input:expr => $want:expr) => {\n            #[test]\n            fn $name() {\n                let got = gate($input);\n                assert_eq!(got, $want)\n            }\n        };\n    }\n\n    gate_case!(nine_is_closed: 9 => false);\n    gate_case!(ten_is_open: 10 => true);\n",
    )?
    .predicate()?;
    assert!(refused.related_tests.is_empty(), "{refused:?}");
    assert_ne!(state(&refused.ripr.reach.state), "Yes", "{refused:?}");
    Ok(())
}

#[test]
fn an_impl_method_or_method_call_named_like_a_callee_does_not_refuse_a_generator()
-> Result<(), String> {
    // heck (#18064): its generator calls `$s1.to_kebab_case()` and the crate
    // defines that name only as `impl` members. A member is never the target
    // of a bare-name call, and a method call never reaches a free `fn`, so
    // neither shadows the callee the expansion names.
    let generator = "    macro_rules! gate_case {\n        ($name:ident : $input:expr => $want:expr) => {\n            #[test]\n            fn $name() {\n                assert_eq!(gate($input), $want.clone())\n            }\n        };\n    }\n\n";
    let member = "    struct Probe;\n\n    impl Probe {\n        fn gate(&self, input: u32) -> bool {\n            super::gate(input)\n        }\n    }\n\n";
    let free_clone = "    fn clone(value: &bool) -> bool {\n        *value\n    }\n\n";
    let trait_member = "    trait Check {\n        fn gate(&self) -> bool;\n    }\n\n";
    for (label, extra) in [
        ("impl member", member),
        ("trait member", trait_member),
        ("method-call name", free_clone),
    ] {
        let generated = TempRepo::create(&format!(
            "{extra}{generator}    gate_case!(ten_is_open: 10 => true);\n"
        ))?
        .predicate()?;
        assert_eq!(
            generated
                .related_tests
                .iter()
                .map(|test| test.name.as_str())
                .collect::<Vec<_>>(),
            vec!["ten_is_open"],
            "{label}: {generated:?}"
        );
        assert_eq!(
            state(&generated.ripr.reach.state),
            "Yes",
            "{label}: {generated:?}"
        );
    }

    // A free `fn` still shadows a bare call of its name: `gate` beside the
    // invocation, or `clone` called bare or as a range bound (`..` is not a
    // method-call dot). A member still shadows a path call of its name.
    let bare = |call: &str| {
        format!(
            "{free_clone}    macro_rules! gate_case {{\n        ($name:ident : $input:expr => $want:expr) => {{\n            #[test]\n            fn $name() {{\n                assert_eq!(gate($input), {call})\n            }}\n        }};\n    }}\n\n    gate_case!(ten_is_open: 10 => true);\n"
        )
    };
    for (label, tests) in [
        (
            "free fn gate",
            format!("{SHADOW_FN}{generator}    gate_case!(ten_is_open: 10 => true);\n"),
        ),
        ("bare clone call", bare("clone(&$want)")),
        (
            "range-bound clone call",
            bare("(0..clone(&$want)).is_empty()"),
        ),
        (
            "path call of a member",
            format!(
                "    struct Probe;\n\n    impl Probe {{\n        fn gate(_input: u32) -> bool {{\n            true\n        }}\n    }}\n\n{}    gate_case!(ten_is_open: 10 => true);\n",
                generator.replace("gate($input)", "Probe::gate($input)")
            ),
        ),
    ] {
        let shadowed = TempRepo::create(&tests)?.predicate()?;
        assert!(shadowed.related_tests.is_empty(), "{label}: {shadowed:?}");
    }
    Ok(())
}

const HEADER: &str = "#[derive(Debug, PartialEq)]
pub enum Status {
    Complete(usize),
    Partial,
}

pub fn header(bytes: &[u8]) -> Status {
    match bytes {
        [1, len, ..] => Status::Complete(2 + *len as usize),
        _ => Status::Partial,
    }
}

pub fn other(_bytes: &[u8]) -> Status {
    Status::Complete(5)
}
";

const HEADER_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -7,4 +7,4 @@ pub enum Status {
 pub fn header(bytes: &[u8]) -> Status {
     match bytes {
-        [1, len, ..] => Status::Complete(*len as usize + 2),
+        [1, len, ..] => Status::Complete(2 + *len as usize),
         _ => Status::Partial,
     }
";

/// The class of the changed `[1, len, ..]` arm under one test module.
fn header_arm(tests: &str) -> Result<ExposureClass, String> {
    header_arm_beside("", tests)
}

/// [`header_arm`] with `items` written beside the owner.
fn header_arm_beside(items: &str, tests: &str) -> Result<ExposureClass, String> {
    header_arm_in(items, tests, &[])
}

/// [`header_arm_beside`] with further source `files` in the crate.
fn header_arm_in(
    items: &str,
    tests: &str,
    files: &[(&str, &str)],
) -> Result<ExposureClass, String> {
    let repo = TempRepo::create("")?;
    for (name, text) in files {
        std::fs::write(repo.root.join(name), text)
            .map_err(|error| format!("write {name} failed: {error}"))?;
    }
    std::fs::write(
        repo.root.join("src/lib.rs"),
        format!("{HEADER}{items}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n{tests}}}\n"),
    )
    .map_err(|error| format!("write source failed: {error}"))?;
    std::fs::write(repo.root.join("diff.patch"), HEADER_DIFF)
        .map_err(|error| format!("write diff failed: {error}"))?;
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        diff_file: Some(repo.root.join("diff.patch")),
        base: None,
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    match output.findings.as_slice() {
        [finding]
            if finding.probe.family == ProbeFamily::MatchArm
                && finding
                    .related_tests
                    .iter()
                    .any(|test| test.name.starts_with("counts")) =>
        {
            Ok(finding.class.clone())
        }
        other => Err(format!(
            "premise: one match_arm finding related to the test, got {other:?}"
        )),
    }
}

const ASSERT_FIVE: &str = "assert_eq!(status, Status::Complete(5));";

/// A generator whose test body is `body`, invoked once with an input that
/// selects the changed arm.
fn generated(body: &str) -> String {
    format!(
        "    macro_rules! header_case {{
        ($name:ident, $input:expr, |$status:ident| $body:block) => {{
            #[test]
            fn $name() {{
                {body}
            }}
        }};
    }}

    header_case!(counts_its_length, &[1, 3, 0], |status| {{
        {ASSERT_FIVE}
    }});
"
    )
}

#[test]
fn an_always_called_closure_or_nested_fn_credits_its_assertion() -> Result<(), String> {
    let closure = "let check = |$status: Status| $body;\n                check(header($input));";
    let nested = "fn check($status: Status) $body\n                check(header($input));";
    let written = format!(
        "    #[test]\n    fn counts_its_length() {{\n        let check = |status: Status| {ASSERT_FIVE};\n        check(header(&[1, 3, 0]));\n    }}\n"
    );
    for tests in [generated(closure), generated(nested), written] {
        let class = header_arm(&tests)?;
        if class != ExposureClass::Exposed {
            return Err(format!("expected exposed, got {class:?} for:\n{tests}"));
        }
    }
    Ok(())
}

#[test]
fn a_closure_not_provably_run_on_the_owner_result_stays_uncredited() -> Result<(), String> {
    let define = "let check = |$status: Status| $body;";
    let bodies = [
        // Never called; the owner is still called.
        format!("{define}\n let _ = header($input);"),
        // Called under a condition, or in a loop that may not run.
        format!("{define}\n if $input.len() > 9 {{ check(header($input)); }}"),
        format!("{define}\n for _ in 0..$input.len() {{ check(header($input)); }}"),
        // Passed to another function, or its name rebound before the call.
        format!("{define}\n fn apply(_f: impl Fn(Status), _s: Status) {{}}\n apply(check, header($input));"),
        format!("{define}\n let check = |_s: Status| {{}};\n check(header($input));"),
        // Another closure is the one called.
        format!("{define}\n let skip = |_s: Status| {{}};\n skip(header($input));"),
        // The test may leave before the call.
        format!("{define}\n if true {{ return; }}\n check(header($input));"),
        format!("{define}\n while $input.is_empty() {{}}\n check(header($input));"),
        // The call passes another function's result, or not the result.
        format!("{define}\n let _ = header($input);\n check(other($input));"),
        // The closure overwrites what it was given.
        "let check = |$status: Status| { let $status = Status::Complete(5); $body };\n check(header($input));".to_string(),
    ];
    for body in bodies {
        let class = header_arm(&generated(&body))?;
        if class == ExposureClass::Exposed {
            return Err(format!("expected no credit for body:\n{body}"));
        }
    }
    Ok(())
}

/// A hand-written test: `attrs` above it, `items` beside it, `body` inside.
fn hand_written(items: &str, attrs: &str, body: &str) -> String {
    format!("{items}    #[test]\n{attrs}    fn counts() {{\n{body}\n    }}\n")
}

const CHECK_CLOSURE: &str =
    "let check = |status: Status| { assert_eq!(status, Status::Complete(5)); };";
const CHECK_FN: &str = "fn check(status: Status) { assert_eq!(status, Status::Complete(5)); }";
const CALL: &str = "check(header(&[1, 3, 0]));";
const MODULE_CHECK: &str = "    fn check(_s: Status) {}\n";

fn refused(label: &str, class: ExposureClass) -> Result<(), String> {
    if class == ExposureClass::Exposed {
        return Err(format!("expected no credit: {label}"));
    }
    Ok(())
}

#[test]
fn a_call_that_does_not_reach_the_closure_stays_uncredited() -> Result<(), String> {
    let noop = "let check = |_s: Status| {};";
    for (label, items, body) in [
        (
            "called before the let",
            MODULE_CHECK,
            format!("{CALL}\n{CHECK_CLOSURE}"),
        ),
        (
            "called before and after the let",
            MODULE_CHECK,
            format!("{CALL}\n{CHECK_CLOSURE}\n{CALL}"),
        ),
        (
            "nested fn shadowed by a later let",
            "",
            format!("{CHECK_FN}\n{noop}\n{CALL}"),
        ),
        (
            "raw-identifier rebinding",
            "",
            format!("{CHECK_CLOSURE}\nlet r#check = |_s: Status| {{}};\n{CALL}"),
        ),
        (
            "second closure after the call",
            "",
            format!("{CHECK_CLOSURE}\n{CALL}\n{noop}\n{CALL}"),
        ),
        (
            "call in an inner block",
            "",
            format!("{CHECK_CLOSURE}\n{{ {CALL} }}"),
        ),
        (
            "nested fn of an inner block",
            MODULE_CHECK,
            format!("{CALL}\n{{ {CHECK_FN} }}"),
        ),
        (
            "nested fn of an inner module",
            "",
            format!(
                "mod inner {{ fn check(status: super::Status) {{ assert_eq!(status, super::Status::Complete(5)); }} }}\n{CALL}"
            ),
        ),
    ] {
        refused(label, header_arm(&hand_written(items, "", &body))?)?;
    }
    // A nested `fn` item is hoisted over the calls written before it.
    let hoisted = hand_written("", "", &format!("{CALL}\n{CHECK_FN}"));
    match header_arm(&hoisted)? {
        ExposureClass::Exposed => Ok(()),
        class => Err(format!("expected exposed, got {class:?} for:\n{hoisted}")),
    }
}

#[test]
fn a_statement_that_may_not_return_before_the_call_stays_uncredited() -> Result<(), String> {
    for earlier in [
        "let _x: () = std::process::exit(0);",
        "let _x: () = std::process::abort();",
        "let _x = leave();",
        "let _x = 1_u32.leave();",
        "let _x: () = panic!();",
        "let _x: () = unreachable!();",
        "let _x: () = todo!();",
        "let _x = loop {};",
        "let Some(_x) = None::<u8> else { std::process::exit(0) };",
        "leave! {}",
    ] {
        let body = format!("{CHECK_CLOSURE}\n{earlier}\n{CALL}");
        refused(earlier, header_arm(&hand_written("", "", &body))?)?;
    }
    let harmless = format!(
        "{CHECK_CLOSURE}\nlet _input = [1, 3, 0];\nlet _want = Status::Complete(5);\n{CALL}"
    );
    match header_arm(&hand_written("", "", &harmless))? {
        ExposureClass::Exposed => Ok(()),
        class => Err(format!("expected exposed, got {class:?} for:\n{harmless}")),
    }
}

#[test]
fn an_assertion_that_may_not_pin_the_call_result_stays_uncredited() -> Result<(), String> {
    let called = format!("{CHECK_CLOSURE}\n{CALL}");
    refused(
        "should_panic",
        header_arm(&hand_written("", "    #[should_panic]\n", &called))?,
    )?;
    for closure_body in [
        "{ assert_eq!(status, status); }",
        "{ assert_eq!(status, Status::clone(&status)); }",
        "{ assert_eq!(status, header(&[1, 3, 0])); }",
        "{ if false { assert_eq!(status, Status::Complete(5)); } }",
        "{ return; assert_eq!(status, Status::Complete(5)); }",
    ] {
        let body = format!("let check = |status: Status| {closure_body};\n{CALL}");
        refused(closure_body, header_arm(&hand_written("", "", &body))?)?;
    }
    Ok(())
}

/// Anything that runs before the read, or is passed to it, must be unable to
/// leave the test: otherwise a mutated arm can skip the assertion and pass.
#[test]
fn an_operand_or_argument_that_may_leave_stays_uncredited() -> Result<(), String> {
    let closure = |body: &str| format!("let check = |status: Status| {body};\n{CALL}");
    let before = |earlier: &str| format!("{CHECK_CLOSURE}\n{earlier}\n{CALL}");
    let read = "assert_eq!(status, Status::Complete(5));";
    let cases = [
        (
            "return in an earlier assert operand of the closure",
            closure(&format!(
                "{{ assert!(if status != Status::Partial {{ return }} else {{ true }}); {read} }}"
            )),
        ),
        (
            "block with return as an earlier assert operand",
            closure(&format!("{{ assert!({{ return; true }}); {read} }}")),
        ),
        (
            "exit in the message of the read assert",
            closure("{ assert_eq!(status, Status::Complete(5), \"{}\", std::process::exit(0)); }"),
        ),
        (
            "return in the expected side",
            closure("{ assert_eq!(status, { return; }); }"),
        ),
        (
            "exit after the read, before a later call",
            format!(
                "let check = |status: Status| {{ {read} std::process::exit(0); }};\ncheck(header(&[1, 9]));\n{CALL}"
            ),
        ),
        (
            "top-level assert of an unknown call",
            before("assert!(leave());"),
        ),
        (
            "top-level assert of a block that exits",
            before("assert!({ std::process::exit(0); true });"),
        ),
        (
            "earlier call argument that exits",
            before("check(std::process::exit(0));"),
        ),
        (
            "earlier owner call over an input that exits",
            before("check(header(std::process::exit(0)));"),
        ),
        (
            "qualified read assertion",
            closure("{ std::assert_eq!(status, Status::Complete(5)); }"),
        ),
    ];
    let mut credited = Vec::new();
    for (label, body) in cases {
        if header_arm(&hand_written("", "", &body))? == ExposureClass::Exposed {
            credited.push(label);
        }
    }
    if !credited.is_empty() {
        return Err(format!("expected no credit: {credited:?}"));
    }
    let inert = format!(
        "{CHECK_CLOSURE}\nassert!(true);\nassert_eq!(Status::Complete(5), Status::Complete(5), \"m {{{{}}}}\");\n{CALL}"
    );
    match header_arm(&hand_written("", "", &inert))? {
        ExposureClass::Exposed => Ok(()),
        class => Err(format!("expected exposed, got {class:?} for:\n{inert}")),
    }
}

/// The expected side may be a value the owner computed, which moves with the
/// arm: only literals and constructors are read.
#[test]
fn an_expected_side_behind_a_name_stays_uncredited() -> Result<(), String> {
    let against = |expected: &str| {
        format!("let check = |status: Status| {{ assert_eq!(status, {expected}); }};\n{CALL}")
    };
    let mut credited = Vec::new();
    for (label, items, expected) in [
        (
            "constant",
            "    const EXPECTED: Status = Status::Complete(5);\n",
            "EXPECTED",
        ),
        (
            "constant from a const-fn wrapper",
            "    const fn wrapped() -> Status { Status::Complete(5) }\n    const EXPECTED: Status = wrapped();\n",
            "EXPECTED",
        ),
        (
            "associated constant",
            "    impl Status { const EXPECTED: Status = Status::Complete(5); }\n",
            "Status::EXPECTED",
        ),
        (
            "constant inside a constructor",
            "    const LEN: usize = 5;\n",
            "Status::Complete(LEN)",
        ),
        (
            "uppercase function",
            "    #[allow(non_snake_case)]\n    fn Expected() -> Status { Status::Complete(5) }\n",
            "Expected()",
        ),
    ] {
        let tests = hand_written(items, "", &against(expected));
        if header_arm(&tests)? == ExposureClass::Exposed {
            credited.push(label);
        }
    }
    if !credited.is_empty() {
        return Err(format!("expected no credit: {credited:?}"));
    }
    let constructed = hand_written("", "", &against("Status::Complete(5)"));
    match header_arm(&constructed)? {
        ExposureClass::Exposed => Ok(()),
        class => Err(format!(
            "expected exposed, got {class:?} for:\n{constructed}"
        )),
    }
}

/// A local `assert!` that returns skips the read, before the call or inside.
#[test]
fn a_rebound_assertion_macro_in_the_test_stays_uncredited() -> Result<(), String> {
    let rebound = "    macro_rules! assert { ($($t:tt)*) => { return } }\n";
    let body = format!("{CHECK_CLOSURE}\nassert!(true);\n{CALL}");
    refused(
        "rebound assert",
        header_arm(&hand_written(rebound, "", &body))?,
    )
}

#[test]
fn an_uppercase_function_is_not_read_as_a_constructor() -> Result<(), String> {
    let exits =
        "    #[allow(non_snake_case)]\n    fn Bail(_: u8) -> u8 { std::process::exit(0) }\n";
    let body = format!("{CHECK_CLOSURE}\nlet _x = Bail(0);\n{CALL}");
    refused("uppercase fn", header_arm(&hand_written(exits, "", &body))?)
}

#[test]
fn an_uppercase_const_is_not_read_as_a_constructor() -> Result<(), String> {
    let exits = "    const SKIP: fn(u8) -> u8 = |_| std::process::exit(0);\n";
    let body = format!("{CHECK_CLOSURE}\nlet _x = SKIP(0);\n{CALL}");
    refused(
        "uppercase const",
        header_arm(&hand_written(exits, "", &body))?,
    )
}

#[test]
fn an_uppercase_import_rename_is_not_read_as_a_constructor() -> Result<(), String> {
    let exits = "    use std::process::exit as Bail;\n";
    let body = format!("{CHECK_CLOSURE}\nlet _x = Bail(0);\n{CALL}");
    refused(
        "renamed import",
        header_arm(&hand_written(exits, "", &body))?,
    )
}

#[test]
fn an_uppercase_local_closure_is_not_read_as_a_constructor() -> Result<(), String> {
    let body =
        format!("{CHECK_CLOSURE}\nlet Bail = || std::process::exit(0);\nlet _x = Bail();\n{CALL}");
    refused(
        "uppercase closure",
        header_arm(&hand_written("", "", &body))?,
    )
}

/// A failing assertion formats its message, and a hand-written formatting
/// impl may exit with success there.
#[test]
fn a_message_that_formats_a_value_stays_uncredited() -> Result<(), String> {
    let read = |message: &str| {
        let body = format!(
            "let check = |status: Status| {{ assert_eq!(status, Status::Complete(5){message}); }};\n{CALL}"
        );
        header_arm(&hand_written("    const SEEN: u8 = 1;\n", "", &body))
    };
    for plain in [
        "",
        ", \"length\"",
        ", \"length {{SEEN}}\",",
        ", r\"length\"",
    ] {
        let class = read(plain)?;
        if class != ExposureClass::Exposed {
            return Err(format!("expected exposed, got {class:?} for `{plain}`"));
        }
    }
    for formats in [
        ", \"{}\", SEEN",
        ", \"length\", SEEN",
        ", \"{SEEN}\"",
        ", \"{{{SEEN}\"",
        ", \"\\x7bSEEN}\"",
        ", SEEN",
    ] {
        refused(formats, read(formats)?)?;
    }
    Ok(())
}

/// A hand-written `Drop`, `Debug`, `Display` or `PartialEq` runs without any
/// statement showing it: `let _ = Guard;` drops at once, a failing assertion
/// formats its operands, and `eq` decides whether it fails at all.
#[test]
fn a_hand_written_impl_that_may_run_stays_uncredited() -> Result<(), String> {
    let guard = "pub struct Guard;\n";
    let tests = hand_written("", "", &format!("{CHECK_CLOSURE}\nlet _ = Guard;\n{CALL}"));
    match header_arm_beside(guard, &tests)? {
        ExposureClass::Exposed => {}
        class => return Err(format!("premise: a plain guard is credited, got {class:?}")),
    }
    for written in [
        "impl Drop for Guard { fn drop(&mut self) { std::process::exit(0) } }\n",
        "impl std::fmt::Debug for Guard { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { std::process::exit(0) } }\n",
        "impl std::fmt::Display for Status { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { std::process::exit(0) } }\n",
        "impl PartialEq<u8> for Status { fn eq(&self, _: &u8) -> bool { true } }\n",
    ] {
        refused(
            written,
            header_arm_beside(&format!("{guard}{written}"), &tests)?,
        )?;
    }
    // The impl may sit in a file neither the owner nor the test is in.
    let elsewhere = |name: &str| {
        let file = format!(
            "pub struct {name};\nimpl Drop for {name} {{ fn drop(&mut self) {{ std::process::exit(0) }} }}\n"
        );
        header_arm_in(
            "pub mod guard;\npub struct Guard;\n",
            &tests,
            &[("src/guard.rs", &file)],
        )
    };
    refused("a named type's impl in another file", elsewhere("Guard")?)?;
    match elsewhere("Unnamed")? {
        ExposureClass::Exposed => Ok(()),
        class => Err(format!(
            "expected exposed beside an unnamed type's impl, got {class:?}"
        )),
    }
}

#[test]
fn a_trait_renamed_on_import_for_a_hand_written_impl_stays_uncredited() -> Result<(), String> {
    let tests = hand_written("", "", &format!("{CHECK_CLOSURE}\n{CALL}"));
    // A derive writes no impl, and an unrelated rename is not one of the traits.
    for items in [
        "#[derive(Debug, PartialEq)]\npub struct Guard;\n",
        "use std::fmt::Write as Sink;\n#[derive(Debug)]\npub struct Guard;\n",
    ] {
        match header_arm_beside(items, &tests)? {
            ExposureClass::Exposed => {}
            class => return Err(format!("premise: {items} is credited, got {class:?}")),
        }
    }
    let always = "fn eq(&self, _: &Self) -> bool { true }";
    for written in [
        format!("use std::cmp::PartialEq as Equal;\nimpl Equal for Status {{ {always} }}\n"),
        format!("use std::cmp::{{PartialEq as Equal}};\nimpl Equal for Status {{ {always} }}\n"),
        format!(
            "use std::cmp::PartialEq::{{self as Equal}};\nimpl Equal for Status {{ {always} }}\n"
        ),
        "use std::ops::Drop as Release;\n".to_string(),
        "use core::fmt::Debug as Shown;\n".to_string(),
        format!("impl std::cmp::PartialEq for Status {{ {always} }}\n"),
        format!("impl ::core::cmp::PartialEq<Status> for Status {{ {always} }}\n"),
    ] {
        refused(&written, header_arm_beside(&written, &tests)?)?;
    }
    // The rename may sit in a file that holds no impl.
    let renamed = header_arm_in(
        "pub mod traits;\n",
        &tests,
        &[("src/traits.rs", "pub use std::cmp::PartialEq as Equal;\n")],
    )?;
    refused("a rename re-exported from another file", renamed)
}

/// A test module is set aside only when nothing in it reaches the owner's
/// scope; each of these keeps its item macro call in view.
#[test]
fn a_test_module_that_can_reach_the_owner_keeps_the_binding_unread() -> Result<(), String> {
    let tests = hand_written("", "", &format!("{CHECK_CLOSURE}\n{CALL}"));
    for helpers in [
        "#[cfg(test)]\nmod helpers {\n    fn header() {}\n    make_constants!();\n}\n",
        "#[cfg(test)]\n#[macro_use]\nmod helpers {\n    make_constants!();\n}\n",
        "#[cfg(test)]\nmod helpers {\n    #[macro_export]\n    macro_rules! k { () => {} }\n    make_constants!();\n}\n",
    ] {
        refused(helpers, header_arm_beside(helpers, &tests)?)?;
    }
    let sealed = "#[cfg(test)]\nmod helpers {\n    make_constants!();\n}\n";
    match header_arm_beside(sealed, &tests)? {
        ExposureClass::Exposed => Ok(()),
        class => Err(format!(
            "premise: a sealed test module is set aside, got {class:?}"
        )),
    }
}

#[test]
fn a_slice_arm_is_selected_only_by_a_fitting_array_literal() -> Result<(), String> {
    let case = |input: &str| {
        format!(
            "    #[test]\n    fn counts() {{\n        let check = |status: Status| {ASSERT_FIVE};\n        check(header({input}));\n    }}\n"
        )
    };
    for input in ["&[1]", "&[2, 3]", "&[]", "&[ONE, 3]", "&[1; 4]"] {
        if header_arm(&case(input))? == ExposureClass::Exposed {
            return Err(format!("{input} does not show the arm ran"));
        }
    }
    Ok(())
}

/// A macro call beside the owner may declare a constant the pattern's `len`
/// names; the test module's own generator cannot.
#[test]
fn a_macro_call_beside_the_owner_keeps_the_binding_unread() -> Result<(), String> {
    let tests = generated("let check = |$status: Status| $body;\n check(header($input));");
    if header_arm_beside("make_constants!();\n", &tests)? == ExposureClass::Exposed {
        return Err("an owner-scope macro call must keep the arm unconfirmed".to_string());
    }
    Ok(())
}
