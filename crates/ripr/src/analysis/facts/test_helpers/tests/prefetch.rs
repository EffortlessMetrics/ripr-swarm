//! #12947: the helper-credit prefetch warms the run memo on the rayon pool
//! and leaves every credit decision to the serial fold.

use super::*;

/// One file with every fold path: a plain `assert_eq!` helper, a helper that
/// invokes its closure parameter, a plain helper handed a call-making closure
/// (#9997), a forwarded closure to a same-file invoker and to an unresolved
/// callee (#9981), and a same-file assertion macro (#9122).
fn every_fold_path() -> String {
    format!(
        "{GATE}#[cfg(test)]\nmod tests {{\n    use super::*;\n\n\
    fn check(x: u32, want: bool) {{\n        assert_eq!(gate(x), want);\n    }}\n\n\
    fn observe(f: impl FnOnce() -> bool, want: bool) {{\n        let got = f();\n        assert_eq!(got, want);\n    }}\n\n\
    fn ignore(want: bool, f: impl FnOnce() -> bool) {{\n        assert_eq!(want, true);\n    }}\n\n\
    fn invoke(f: impl FnOnce() -> bool, want: bool) {{\n        let got = f();\n        assert_eq!(got, want);\n    }}\n\n\
    fn forward(f: impl FnOnce() -> bool, want: bool) {{\n        invoke(f, want);\n        assert!(want);\n    }}\n\n\
    fn escape(f: impl FnOnce() -> bool, want: bool) {{\n        elsewhere::run(f);\n        assert!(want);\n    }}\n\n\
    macro_rules! assert_gate {{\n        ($x:expr) => {{ assert!(gate($x)); }};\n    }}\n\n\
    #[test]\n    fn plain() {{\n        check(10, false);\n        check(11, true);\n    }}\n\n\
    #[test]\n    fn callback() {{\n        observe(|| gate(11), true);\n    }}\n\n\
    #[test]\n    fn withheld() {{\n        ignore(true, || gate(11));\n    }}\n\n\
    #[test]\n    fn forwarded() {{\n        forward(|| gate(11), true);\n    }}\n\n\
    #[test]\n    fn unresolved() {{\n        escape(|| gate(11), true);\n    }}\n\n\
    #[test]\n    fn via_macro() {{\n        assert_gate!(11);\n    }}\n}}\n"
    )
}

fn all_tests(index: &RustIndex) -> Vec<TestFact> {
    index.tests().iter().cloned().collect()
}

#[test]
fn prefetched_credit_equals_the_fold_alone() -> Result<(), Box<dyn Error>> {
    let source = every_fold_path();
    let _ = take_prefetch_runs();
    let alone = with_fold_alone(|| index_for(&source))?;
    assert_eq!(take_prefetch_runs(), 0, "the fold alone");
    let prefetched = index_for(&source)?;
    assert_eq!(take_prefetch_runs(), 1, "the build prefetched");

    // Premise: the fixture reaches the credited, withheld and limit paths.
    let plain = test_named(&alone, "plain")?;
    assert_eq!(assertion_texts(plain), vec!["assert_eq!(gate(x), want);"]);
    let callback = test_named(&alone, "callback")?;
    assert_eq!(assertion_texts(callback), vec!["assert_eq!(got, want);"]);
    let withheld = test_named(&alone, "withheld")?;
    assert!(
        withheld.assertions.is_empty(),
        "{:?}",
        assertion_texts(withheld)
    );
    let forwarded = test_named(&alone, "forwarded")?;
    assert!(
        assertion_texts(forwarded).contains(&"assert_eq!(got, want);"),
        "{:?}",
        assertion_texts(forwarded)
    );
    assert!(test_named(&alone, "unresolved")?.assertions.is_empty());
    assert!(
        !alone.forwarded_callback_limits.is_empty(),
        "premise: the unresolved forward is a named limit"
    );
    assert!(!test_named(&alone, "via_macro")?.assertions.is_empty());

    assert_eq!(all_tests(&alone), all_tests(&prefetched));
    assert_eq!(
        alone.forwarded_callback_limits,
        prefetched.forwarded_callback_limits
    );
    Ok(())
}

#[test]
fn prefetch_leaves_the_fold_no_parse_of_its_own() -> Result<(), Box<dyn Error>> {
    // Only the prefetched paths: plain and invoked-callback helpers.
    let source = format!(
        "{GATE}#[cfg(test)]\nmod tests {{\n    use super::*;\n\n\
    fn check(x: u32, want: bool) {{\n        assert_eq!(gate(x), want);\n    }}\n\n\
    fn observe(f: impl FnOnce() -> bool, want: bool) {{\n        let got = f();\n        assert_eq!(got, want);\n    }}\n\n\
    #[test]\n    fn plain() {{\n        check(10, false);\n        check(11, true);\n    }}\n\n\
    #[test]\n    fn callback() {{\n        observe(|| gate(11), true);\n    }}\n}}\n"
    );
    let mut index = index_for(&source)?;
    let credited = all_tests(&index);
    assert_eq!(
        assertion_texts(test_named(&index, "callback")?),
        vec!["assert_eq!(got, want);"]
    );

    // Alone, the fold parses each test and helper body itself: the plain
    // call's closure check and oracles, and the callback helper's invoked
    // parameters, the test's closure positions and its oracles.
    with_fold_alone(|| credit_same_file_assertion_helpers(&mut index));
    assert_eq!(last_fold_parses(), 5);

    // Prefetched, every one of those bodies was parsed before the fold
    // (on the rayon pool when the batch splits), and the fold only reads the
    // memo. The credit is unchanged (idempotent, #8547).
    credit_same_file_assertion_helpers(&mut index);
    assert_eq!(last_fold_parses(), 0);
    assert_eq!(all_tests(&index), credited);
    Ok(())
}

/// #8629: what decides whether a helper is plain reads the helper, not the
/// test, so more tests of one helper add no parse of it. Only a parse can
/// admit the first three: a gated statement (#17761), an inert nested `fn`
/// (#20607) and an awaited `async fn` (#20539). The fourth holds a closure,
/// which refuses it whatever its tests say.
#[test]
fn a_helper_is_read_once_however_many_tests_call_it() -> Result<(), Box<dyn Error>> {
    let source = |tests: usize| {
        let calls = (0..tests)
            .map(|at| {
                format!(
                    "    #[test]\n    fn gated_{at}() {{ gated(10, false); }}\n\n\
    #[test]\n    fn nested_{at}() {{ nested(10, false); }}\n\n\
    #[tokio::test]\n    async fn waited_{at}() {{ waited(10, false).await; }}\n\n\
    #[test]\n    fn mapped_{at}() {{ mapped(10, false); }}\n\n"
                )
            })
            .collect::<String>();
        format!(
            "{GATE}#[cfg(test)]\nmod tests {{\n    use super::*;\n\n\
    fn gated(x: u32, want: bool) {{\n        #[cfg(unix)]\n        note();\n        assert_eq!(gate(x), want);\n    }}\n\n\
    fn nested(x: u32, want: bool) {{\n        fn same(x: u32) -> u32 {{ x }}\n        assert_eq!(gate(x), want);\n    }}\n\n\
    async fn waited(x: u32, want: bool) {{\n        assert_eq!(gate(x), want);\n    }}\n\n\
    fn mapped(x: u32, want: bool) {{\n        let got = Some(x).map(|x| gate(x));\n        assert_eq!(got, Some(want));\n    }}\n\n{calls}}}\n"
        )
    };
    let second_pass_parses = |tests: usize| -> Result<usize, Box<dyn Error>> {
        let mut index = index_for(&source(tests))?;
        for at in 0..tests {
            for name in ["gated", "nested", "waited"] {
                let test = test_named(&index, &format!("{name}_{at}"))?;
                assert_eq!(assertion_texts(test), vec!["assert_eq!(gate(x), want);"]);
            }
            let mapped = test_named(&index, &format!("mapped_{at}"))?;
            assert!(mapped.assertions.is_empty(), "premise: refused");
        }
        // One scope, as in a run, which builds several overlapping indexes.
        let _run = crate::analysis::syntax::run_memo::enter();
        credit_same_file_assertion_helpers(&mut index);
        let before = crate::analysis::syntax::nesting_parse_calls();
        credit_same_file_assertion_helpers(&mut index);
        Ok(crate::analysis::syntax::nesting_parse_calls() - before)
    };
    assert_eq!(second_pass_parses(1)?, 0, "a later index asks nothing new");
    assert_eq!(second_pass_parses(5)?, 0, "nor does one with more tests");

    // Within one pass, no helper is parsed for a second test.
    let first_pass_parses = |tests: usize| -> Result<usize, Box<dyn Error>> {
        let mut index = index_for(&source(tests))?;
        with_fold_alone(|| credit_same_file_assertion_helpers(&mut index));
        Ok(last_fold_parses())
    };
    let one = first_pass_parses(1)?;
    let five = first_pass_parses(5)?;
    // Each further test of a plain helper parses its own body for the closure
    // check, and the awaiting one also for its mentions of the helper. A test
    // of the refused helper is not parsed at all.
    assert_eq!(five - one, 4 * (3 + 1), "one test: {one}, five: {five}");
    Ok(())
}
