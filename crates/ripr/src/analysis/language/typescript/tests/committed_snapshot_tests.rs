//! RIPR-SPEC-0258: a committed snapshot entry the assertion compares with
//! reads `snapshot` / strong; every shape whose entry cannot be named keeps
//! `snapshot` / medium.

use super::*;

const JEST_HEADER: &str = "// Jest Snapshot v1, https://jestjs.io/docs/snapshot-testing\n\n";
const VITEST_HEADER: &str = "// Vitest Snapshot v1, https://vitest.dev/guide/snapshot.html\n\n";

const PRICE_TEST: &str = "import { price } from \"../src/price\";\n\ntest(\"price\", () => {\n  expect(price(150)).toMatchSnapshot();\n});\n";

fn entry(key: &str, value: &str) -> String {
    format!("exports[`{key}`] = `{value}`;\n\n")
}

/// Write `files` under a fresh root (with a `.git` marker, so the config walk
/// has a repository boundary), extract `test/price.test.ts`, promote,
/// and return each `toMatchSnapshot` assertion's strength in test order.
fn strengths(
    label: &str,
    test_source: &str,
    files: &[(&str, &str)],
) -> Result<Vec<OracleStrength>, String> {
    let root = ts_unique_tempdir(label)?;
    let written = files
        .iter()
        .try_for_each(|(path, contents)| ts_write_file(&root.join(path), contents))
        .and_then(|()| ts_write_file(&root.join(".git/HEAD"), "x\n"))
        .and_then(|()| ts_write_file(&root.join("test/price.test.ts"), test_source));
    let relative = Path::new("test/price.test.ts");
    let mut tests = extract_tests(relative, test_source);
    if written.is_ok() {
        promote_committed_snapshots(&root, relative, test_source, &mut tests);
    }
    let _ = std::fs::remove_dir_all(&root);
    written?;
    Ok(tests
        .iter()
        .flat_map(|test| &test.assertions)
        .filter(|assertion| assertion.matcher == "toMatchSnapshot")
        .map(|assertion| assertion.oracle_strength.clone())
        .collect())
}

fn jest_snap(entries: &[(&str, &str)]) -> String {
    let body: String = entries
        .iter()
        .map(|(key, value)| entry(key, value))
        .collect();
    format!("{JEST_HEADER}{body}")
}

#[test]
fn generic_or_bracket_snapshot_calls_are_counted_and_refuse() -> Result<(), String> {
    // #8031: a second call the counter sees must not hide behind its spelling.
    let snap = jest_snap(&[("price 1", "140")]);
    for second in [
        "expect(price(90)).toMatchSnapshot<number>();",
        "expect(price(90))[\"toMatchSnapshot\"]();",
        "expect(price(90)).toMatchSnapshot.call(this);",
        "expect(price(90)).toMatchSnapshot?.();",
        "expect(price(90))[\"toMatchSnapshot\" ]();",
        "expect(price(90)).toMatchSnapshot /* c */ ();",
        "expect(price(90)).toMatchSnapshot!();",
    ] {
        let source = format!(
            "import {{ price }} from \"../src/price\";\n\ntest(\"price\", () => {{\n  expect(price(150)).toMatchSnapshot();\n  {second}\n}});\n"
        );
        let got = strengths("snap-generic", &source, &[(SNAP_PATH, &snap)])?;
        assert!(
            got.iter()
                .all(|strength| *strength != OracleStrength::Strong),
            "{second}: {got:?}"
        );
    }
    Ok(())
}

#[test]
fn line_comment_value_reference_and_alias_snapshot_spellings_refuse() -> Result<(), String> {
    // #8895: each spelling is its own check so one pass cannot hide another.
    let snap = jest_snap(&[("price 1", "140")]);
    let seconds = [
        "expect(price(90)).toMatchSnapshot // c\n();",
        "(expect(price(90)).toMatchSnapshot)();",
        "(expect(price(90)).toMatchSnapshot as any)();",
        "(expect(price(90)).toMatchSnapshot satisfies Fn)();",
        "const f = expect(price(90)).toMatchSnapshot; f();",
        "const { toMatchSnapshot: g } = expect(price(90)); g();",
        "const h = expect(price(90)).toMatchSnapshot.bind(null); h(); h();",
    ];
    for second in seconds {
        let source = format!(
            "import {{ price }} from \"../src/price\";\n\ntest(\"price\", () => {{\n  expect(price(150)).toMatchSnapshot();\n  {second}\n}});\n"
        );
        let got = strengths("snap-undercount", &source, &[(SNAP_PATH, &snap)])?;
        assert!(
            got.iter()
                .all(|strength| *strength != OracleStrength::Strong),
            "{second}: {got:?}"
        );
    }
    // Control: the one honest call stays strong.
    assert_eq!(
        strengths("snap-undercount-ok", PRICE_TEST, &[(SNAP_PATH, &snap)])?,
        vec![OracleStrength::Strong]
    );
    Ok(())
}

#[test]
fn snapshot_calls_counts_each_spelling() {
    let cases: [(&str, usize); 25] = [
        ("a.toMatchSnapshot()", 1),
        ("a.toMatchSnapshot // c\n()", 1),
        ("(a.toMatchSnapshot)()", 2),
        ("(a.toMatchSnapshot as any)()", 2),
        ("(a.toMatchSnapshot satisfies F)()", 2),
        ("const f = a.toMatchSnapshot; f()", 2),
        ("toMatchSnapshotLike", 0),
        ("see the Snapshot docs", 0),
        ("a.toMatchSnapshot // c", 2),
        ("a.toMatchSnapshot(); b.toMatchSnapshot()", 2),
        ("a.toMatchSnapshot // note\r()", 1),
        ("a.toMatchSnapshot // note\u{2028}()", 1),
        ("a.toMatchSnapshot // note\u{2029}()", 1),
        ("a.toMatchSnapshot // note\r\n()", 1),
        ("const f = a.toMatchSnapshot.bind(null); f()", 2),
        ("a.toMatchSnapshot.call(this)", 1),
        ("a.toMatchSnapshot.apply(this, [])", 1),
        ("a.toMatchInlineSnapshot('x')", 1),
        ("const f = a.toThrowErrorMatchingSnapshot; f()", 2),
        ("import { toMatchSnapshot } from 'x'", 2),
        ("// uses toMatchSnapshot below\n", 2),
        ("type FooSnapshot = string;", 0),
        ("const s = getSnapshot;", 0),
        ("a.toMatchSnapshot\u{301}()", 2),
        ("a.toMatchSnapshot\u{200c}()", 2),
    ];
    for (text, want) in cases {
        assert_eq!(snapshot_calls(text), want, "{text}");
    }
}

#[test]
fn line_comment_ending_in_any_line_terminator_keeps_honest_call_strong() -> Result<(), String> {
    // The `//` comment stops at CR, U+2028 and U+2029 too, so the real `()`
    // after it is a call (one), not a value reference (two) that refuses.
    let snap = jest_snap(&[("price 1", "140")]);
    for terminator in ["\r", "\u{2028}", "\u{2029}", "\r\n"] {
        let source = format!(
            "import {{ price }} from \"../src/price\";\n\ntest(\"price\", () => {{\n  expect(price(150)).toMatchSnapshot // note{terminator}();\n}});\n"
        );
        let got = strengths("snap-terminator", &source, &[(SNAP_PATH, &snap)])?;
        assert_eq!(got, vec![OracleStrength::Strong], "{terminator:?}");
    }
    Ok(())
}

#[test]
fn non_matcher_snapshot_names_do_not_refuse_an_honest_call() -> Result<(), String> {
    // #8895: only matcher-shaped value references refuse; other `...Snapshot`
    // names are not the runner's counter.
    let snap = jest_snap(&[("price 1", "140")]);
    for prefix in [
        "type FooSnapshot = string;\n",
        "const read = getSnapshot;\n",
        "const toMatchSnapshotLike = 1;\n",
    ] {
        let source = format!("{prefix}{PRICE_TEST}");
        let got = strengths("snap-non-matcher", &source, &[(SNAP_PATH, &snap)])?;
        assert_eq!(got, vec![OracleStrength::Strong], "{prefix}");
    }
    Ok(())
}

const SNAP_PATH: &str = "test/__snapshots__/price.test.ts.snap";

#[test]
fn committed_jest_snapshot_entry_reads_strong() -> Result<(), String> {
    let snap = jest_snap(&[("price 1", "140")]);
    assert_eq!(
        strengths("snap-jest", PRICE_TEST, &[(SNAP_PATH, &snap)])?,
        vec![OracleStrength::Strong]
    );
    Ok(())
}

/// #10017: the extraction is cached by (path, bytes), but promotion reads the
/// snapshot file on every run. An unchanged test file must see a snapshot
/// entry added, changed or removed between two runs, and promotion on a
/// clone must not leak into the cached tests.
#[test]
fn cached_extraction_still_sees_snapshot_file_changes() -> Result<(), String> {
    let root = ts_unique_tempdir("snap-cached")?;
    ts_write_file(&root.join(".git/HEAD"), "x\n")?;
    ts_write_file(&root.join("test/price.test.ts"), PRICE_TEST)?;
    let relative = Path::new("test/price.test.ts");
    let strength_now = |root: &Path| {
        let cached = super::super::extraction_cache::test_extraction_cached(relative, PRICE_TEST);
        let mut tests = cached.0.clone();
        promote_committed_snapshots(root, relative, PRICE_TEST, &mut tests);
        let strengths: Vec<OracleStrength> = tests
            .iter()
            .flat_map(|test| &test.assertions)
            .map(|assertion| assertion.oracle_strength.clone())
            .collect();
        let unpromoted: Vec<OracleStrength> = cached
            .0
            .iter()
            .flat_map(|test| &test.assertions)
            .map(|assertion| assertion.oracle_strength.clone())
            .collect();
        (strengths, unpromoted)
    };
    let (without_snapshot, unpromoted) = strength_now(&root);
    assert!(
        without_snapshot
            .iter()
            .all(|strength| *strength != OracleStrength::Strong),
        "no committed entry yet: {without_snapshot:?}"
    );
    ts_write_file(&root.join(SNAP_PATH), &jest_snap(&[("price 1", "140")]))?;
    let (with_snapshot, still_unpromoted) = strength_now(&root);
    assert_eq!(with_snapshot, vec![OracleStrength::Strong]);
    assert_eq!(
        unpromoted, still_unpromoted,
        "promotion on a clone must not change the cached tests"
    );
    ts_write_file(&root.join(SNAP_PATH), &jest_snap(&[("other 1", "1")]))?;
    let (after_removal, _) = strength_now(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        after_removal
            .iter()
            .all(|strength| *strength != OracleStrength::Strong),
        "the entry was replaced, so the cached extraction must not keep it strong: {after_removal:?}"
    );
    Ok(())
}

#[test]
fn committed_snapshot_keys_join_describe_titles_per_runner() -> Result<(), String> {
    let test = "describe(\"price\", () => {\n  it(\"caps\", () => {\n    expect(price(150)).toMatchSnapshot();\n  });\n});\n";
    let jest = jest_snap(&[("price caps 1", "140")]);
    assert_eq!(
        strengths("snap-describe-jest", test, &[(SNAP_PATH, &jest)])?,
        vec![OracleStrength::Strong]
    );
    let vitest = format!("{VITEST_HEADER}{}", entry("price > caps 1", "140"));
    let vitest_config = ("vitest.config.ts", "export default { test: {} };");
    assert_eq!(
        strengths(
            "snap-describe-vitest",
            test,
            &[(SNAP_PATH, &vitest), vitest_config]
        )?,
        vec![OracleStrength::Strong]
    );
    // Each runner's own separator only: a Vitest file keyed the Jest way
    // holds no entry this assertion compares with.
    let crossed = format!("{VITEST_HEADER}{}", entry("price caps 1", "140"));
    assert_eq!(
        strengths(
            "snap-describe-crossed",
            test,
            &[(SNAP_PATH, &crossed), vitest_config]
        )?,
        vec![OracleStrength::Medium]
    );
    Ok(())
}

#[test]
fn snapshot_without_its_committed_entry_stays_medium() -> Result<(), String> {
    let medium = vec![OracleStrength::Medium];
    // No file, another test's entry, an unknown header.
    assert_eq!(strengths("snap-none", PRICE_TEST, &[])?, medium);
    let other = jest_snap(&[("total 1", "140")]);
    assert_eq!(
        strengths("snap-other", PRICE_TEST, &[(SNAP_PATH, &other)])?,
        medium
    );
    let unknown = format!("// Snapshot v2\n\n{}", entry("price 1", "140"));
    assert_eq!(
        strengths("snap-header", PRICE_TEST, &[(SNAP_PATH, &unknown)])?,
        medium
    );
    // An entry the runner did not write (here, in a comment) is not one.
    let commented = format!("{JEST_HEADER}// {}", entry("price 1", "140"));
    assert_eq!(
        strengths("snap-commented", PRICE_TEST, &[(SNAP_PATH, &commented)])?,
        medium
    );
    // A second entry means the assertion ran twice when the file was written.
    let twice = jest_snap(&[("price 1", "140"), ("price 2", "150")]);
    assert_eq!(
        strengths("snap-twice", PRICE_TEST, &[(SNAP_PATH, &twice)])?,
        medium
    );
    Ok(())
}

#[test]
fn snapshot_whose_counter_cannot_be_named_stays_medium() -> Result<(), String> {
    let snap = jest_snap(&[("price 1", "140")]);
    let files = [(SNAP_PATH, snap.as_str())];
    let medium = |count: usize| vec![OracleStrength::Medium; count];
    // Two snapshot calls in the body, counting an inline snapshot.
    let two = "test(\"price\", () => {\n  expect(price(150)).toMatchSnapshot();\n  expect(price(90)).toMatchInlineSnapshot(`90`);\n});\n";
    assert_eq!(strengths("snap-two-calls", two, &files)?, medium(1));
    // A hook advances the counter outside the test body.
    let hook = "afterEach(() => {\n  expect(log()).toMatchSnapshot();\n});\ntest(\"price\", () => {\n  expect(price(150)).toMatchSnapshot();\n});\n";
    assert_eq!(strengths("snap-hook", hook, &files)?, medium(1));
    // Two tests sharing a title share a counter.
    let shared = "test(\"price\", () => {\n  expect(price(150)).toMatchSnapshot();\n});\ntest(\"price\", () => {\n  expect(price(90)).toMatchSnapshot();\n});\n";
    assert_eq!(strengths("snap-shared", shared, &files)?, medium(2));
    // A hint changes the key.
    let hint = "test(\"price\", () => {\n  expect(price(150)).toMatchSnapshot(\"cap\");\n});\n";
    assert_eq!(strengths("snap-hint", hint, &files)?, medium(1));
    // Whitespace before `(` still calls the matcher and advances the counter.
    let spaced = "test(\"price\", () => {\n  expect(1).toMatchSnapshot ();\n  expect(price(150)).toMatchSnapshot();\n});\n";
    assert_eq!(strengths("snap-spaced", spaced, &files)?, medium(2));
    // Titles in two describes that join to the same key share its counter.
    let joined = "describe(\"a b\", () => {\n  test(\"c\", () => {\n    expect(price(150)).toMatchSnapshot();\n  });\n});\ndescribe(\"a\", () => {\n  test(\"b c\", () => {\n    expect(price(90)).toMatchSnapshot();\n  });\n});\n";
    let joined_snap = jest_snap(&[("a b c 1", "140")]);
    assert_eq!(
        strengths("snap-joined", joined, &[(SNAP_PATH, &joined_snap)])?,
        medium(2)
    );
    // Concurrent tests may record a snapshot under another test's title.
    let concurrent =
        "test.concurrent(\"price\", async () => {\n  expect(price(150)).toMatchSnapshot();\n});\n";
    assert_eq!(strengths("snap-concurrent", concurrent, &files)?, medium(1));
    // The file escapes these characters in its keys, and an empty title has
    // no key of its own. The file holds the title both raw and as written in
    // the source, so only the title guard refuses.
    for (title, raw) in [
        ("pri`ce", "pri`ce"),
        ("pri$ce", "pri$ce"),
        ("pri\\\\ce", "pri\\ce"),
        ("", ""),
    ] {
        let test =
            format!("test(\"{title}\", () => {{\n  expect(price(150)).toMatchSnapshot();\n}});\n");
        let written = format!("{title} 1");
        let unescaped = format!("{raw} 1");
        let mut keys = vec![(written.as_str(), "140")];
        if unescaped != written {
            keys.push((unescaped.as_str(), "140"));
        }
        let snap = jest_snap(&keys);
        assert_eq!(
            strengths("snap-escaped", &test, &[(SNAP_PATH, &snap)])?,
            medium(1),
            "{title}"
        );
    }
    Ok(())
}

#[test]
fn snapshot_input_differing_from_head_stays_medium() -> Result<(), String> {
    // A committed-history run reads the test at `HEAD`: a `.snap` file or
    // runner config that differs there (edited, untracked, ignored) is not
    // what `HEAD` holds.
    let snap = jest_snap(&[("price 1", "140")]);
    for (label, dirty, expected) in [
        (
            "snap-clean-inputs",
            "src/__snapshots__/other.test.ts.snap",
            OracleStrength::Strong,
        ),
        ("snap-dirty-entry", SNAP_PATH, OracleStrength::Medium),
        ("snap-dirty-config", "package.json", OracleStrength::Medium),
        (
            "snap-dirty-test-config",
            "test/jest.config.js",
            OracleStrength::Medium,
        ),
    ] {
        let root = ts_unique_tempdir(label)?;
        let written = ts_write_file(&root.join(SNAP_PATH), &snap)
            .and_then(|()| ts_write_file(&root.join(".git/HEAD"), "x\n"))
            .and_then(|()| ts_write_file(&root.join("test/price.test.ts"), PRICE_TEST));
        let relative = Path::new("test/price.test.ts");
        let mut tests = extract_tests(relative, PRICE_TEST);
        let overlay =
            crate::analysis::committed_source::CommittedSourceOverlay::from_entries(&root, [])
                .with_snapshot_inputs(&[dirty]);
        if written.is_ok() {
            crate::analysis::committed_source::with_overlay(
                Some(std::sync::Arc::new(overlay)),
                || promote_committed_snapshots(&root, relative, PRICE_TEST, &mut tests),
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        written?;
        let strengths: Vec<OracleStrength> = tests
            .iter()
            .flat_map(|test| &test.assertions)
            .map(|assertion| assertion.oracle_strength.clone())
            .collect();
        assert_eq!(strengths, vec![expected], "{dirty}");
    }
    Ok(())
}

#[test]
fn snapshot_location_or_update_override_stays_medium() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    let vitest = format!("{VITEST_HEADER}{}", entry("price 1", "140"));
    for (config, text, snap) in [
        (
            "jest.config.js",
            "module.exports = { snapshotResolver: \"./resolver.js\" };",
            &jest,
        ),
        (
            "jest.config.js",
            "module.exports = { updateSnapshot: \"all\" };",
            &jest,
        ),
        (
            "package.json",
            "{ \"scripts\": { \"test\": \"jest -u\" } }",
            &jest,
        ),
        (
            "package.json",
            "{ \"scripts\": { \"test\": \"jest\t-u\" } }",
            &jest,
        ),
        (
            "jest.config.js",
            "module.exports = { snapshotFormat: { escapeString: false } };",
            &jest,
        ),
        (
            "package.json",
            "{ \"scripts\": { \"test\": \"jest --updateSnapshot\" } }",
            &jest,
        ),
        (
            "package.json",
            "{ \"jest\": { \"args\": [\"-u\"] } }",
            &jest,
        ),
        (
            "test/package.json",
            "{ \"scripts\": { \"test\": \"vitest --update\" } }",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "export default { test: { resolveSnapshotPath: (p) => p } };",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "export default { test: { snapshotEnvironment: \"./env.ts\" } };",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "export default { test: { update: true } };",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "export default { test: { update : true } };",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "export default { test: { \"update\": true } };",
            &vitest,
        ),
        (
            "vite.config.ts",
            "export default { test: { update: true } };",
            &vitest,
        ),
        (
            "vitest.workspace.ts",
            "export default [{ test: { resolveSnapshotPath: (p) => p } }];",
            &vitest,
        ),
        // The header names the runner that wrote the file: Vitest keys a
        // file Jest left with ` > `, and Jest the reverse.
        ("vitest.config.ts", "export default { test: {} };", &jest),
        (
            "package.json",
            "{ \"scripts\": { \"test\": \"jest\" } }",
            &vitest,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-override",
                PRICE_TEST,
                &[(SNAP_PATH, snap), (config, text)]
            )?,
            vec![OracleStrength::Medium],
            "{config}: {text}"
        );
    }
    // A config that only names the runner keeps the default location, and a
    // `package.json` script named `update` is not Vitest's option.
    for (config, text, snap) in [
        (
            "package.json",
            "{ \"scripts\": { \"test\": \"jest --ci\", \"update\": \"npm i\" } }",
            &jest,
        ),
        ("vitest.config.ts", "export default { test: {} };", &vitest),
    ] {
        assert_eq!(
            strengths(
                "snap-plain-config",
                PRICE_TEST,
                &[(SNAP_PATH, snap), (config, text)]
            )?,
            vec![OracleStrength::Strong],
            "{config}: {text}"
        );
    }
    Ok(())
}

fn hinted(hint: &str) -> String {
    format!("test(\"price\", () => {{\n  expect(price(150)).toMatchSnapshot({hint});\n}});\n")
}

#[test]
fn committed_jest_hint_entry_reads_strong() -> Result<(), String> {
    // Jest keys `toMatchSnapshot("cap")` as `<title>: cap <counter>`.
    let snap = jest_snap(&[("price: cap 1", "140")]);
    for hint in ["\"cap\"", "'cap'", " \"cap\" "] {
        assert_eq!(
            strengths("snap-hint-jest", &hinted(hint), &[(SNAP_PATH, &snap)])?,
            vec![OracleStrength::Strong],
            "{hint}"
        );
    }
    let described = "describe(\"d\", () => {\n  it(\"price\", () => {\n    expect(price(150)).toMatchSnapshot(\"cap more\");\n  });\n});\n";
    let described_snap = jest_snap(&[("d price: cap more 1", "140")]);
    assert_eq!(
        strengths(
            "snap-hint-describe",
            described,
            &[(SNAP_PATH, &described_snap)]
        )?,
        vec![OracleStrength::Strong]
    );
    // A test whose title only starts the key does not share its counter.
    let neighbour = format!(
        "{}test(\"pri\", () => {{\n  expect(price(9)).toMatchSnapshot();\n}});\n",
        hinted("\"cap\"")
    );
    let neighbour_snap = jest_snap(&[("price: cap 1", "140"), ("pri 1", "9")]);
    assert_eq!(
        strengths(
            "snap-hint-neighbour",
            &neighbour,
            &[(SNAP_PATH, &neighbour_snap)]
        )?,
        vec![OracleStrength::Strong; 2]
    );
    Ok(())
}

#[test]
fn hinted_snapshot_without_its_exact_entry_stays_medium() -> Result<(), String> {
    let medium = |count: usize| vec![OracleStrength::Medium; count];
    let cap = hinted("\"cap\"");
    for (label, entries) in [
        // A wrong hint, the unhinted key, a key without the `: ` joint.
        ("snap-hint-wrong", vec![("price: cape 1", "140")]),
        ("snap-hint-unhinted", vec![("price 1", "140")]),
        ("snap-hint-joint", vec![("price cap 1", "140")]),
        // A second entry means the call ran twice when the file was written.
        (
            "snap-hint-twice",
            vec![("price: cap 1", "140"), ("price: cap 2", "150")],
        ),
    ] {
        let snap = jest_snap(&entries);
        assert_eq!(
            strengths(label, &cap, &[(SNAP_PATH, &snap)])?,
            medium(1),
            "{label}"
        );
    }
    // A missing file.
    assert_eq!(strengths("snap-hint-none", &cap, &[])?, medium(1));
    // The entry under a hint that is not a plain string literal, or one the
    // file escapes or Jest drops.
    for (hint, raw) in [
        ("`cap`", "cap"),
        ("hint", "cap"),
        ("\"ca\" + \"p\"", "ca"),
        ("\"cap\", \"x\"", "cap"),
        ("/* c */ \"cap\"", "cap"),
        ("\"ca$p\"", "ca$p"),
        ("\"ca\\\\p\"", "ca\\p"),
        ("\"ca\\\\p\"", "ca\\\\p"),
        ("\"\"", ""),
    ] {
        let hinted_key = format!("price: {raw} 1");
        let snap = jest_snap(&[(hinted_key.as_str(), "140"), ("price 1", "140")]);
        assert_eq!(
            strengths("snap-hint-shape", &hinted(hint), &[(SNAP_PATH, &snap)])?,
            medium(1),
            "{hint}"
        );
    }
    // Vitest's hinted key is not read.
    let vitest = format!(
        "{VITEST_HEADER}{}{}",
        entry("price > cap 1", "140"),
        entry("price: cap 1", "140")
    );
    assert_eq!(
        strengths(
            "snap-hint-vitest",
            &cap,
            &[
                (SNAP_PATH, &vitest),
                ("vitest.config.ts", "export default { test: {} };")
            ]
        )?,
        medium(1)
    );
    Ok(())
}

#[test]
fn hinted_snapshot_sharing_its_counter_stays_medium() -> Result<(), String> {
    let medium = |count: usize| vec![OracleStrength::Medium; count];
    let snap = jest_snap(&[("price: cap 1", "140"), ("price 1", "90")]);
    let files = [(SNAP_PATH, snap.as_str())];
    // Two tests titled `price`: the other's call may use the same hint.
    let duplicate = "test(\"price\", () => {\n  expect(price(150)).toMatchSnapshot(\"cap\");\n});\ntest(\"price\", () => {\n  expect(price(90)).toMatchSnapshot();\n});\n";
    assert_eq!(strengths("snap-hint-dup", duplicate, &files)?, medium(2));
    // A test titled `price: cap` keys its unhinted call the same way.
    let titled = "test(\"price\", () => {\n  expect(price(150)).toMatchSnapshot(\"cap\");\n});\ntest(\"price: cap\", () => {\n  expect(price(90)).toMatchSnapshot();\n});\n";
    assert_eq!(strengths("snap-hint-titled", titled, &files)?, medium(2));
    // A second snapshot call in the body.
    let two = "test(\"price\", () => {\n  expect(price(150)).toMatchSnapshot(\"cap\");\n  expect(price(90)).toMatchSnapshot(\"cap\");\n});\n";
    assert_eq!(strengths("snap-hint-two", two, &files)?, medium(2));
    // A string naming the matcher next to a call the body count misses:
    // the hint must not be read from the string.
    let mentioned = "test(\"price\", () => {\n  const doc = 'x.toMatchSnapshot(\"cap\")';\n  expect(price(150)).toMatchSnapshot<number>(\"real\");\n});\n";
    assert_eq!(
        strengths("snap-hint-mentioned", mentioned, &files)?,
        medium(1)
    );
    // Vitest keys a hint `<title> > <hint>`, so a top-level `price` shares
    // the counter of `price > cap` even though its hint is not read.
    let vitest = format!("{VITEST_HEADER}{}", entry("price > cap 1", "140"));
    let vitest_files = [
        (SNAP_PATH, vitest.as_str()),
        ("vitest.config.ts", "export default { test: {} };"),
    ];
    let vitest_shared = "describe(\"price\", () => {\n  test(\"cap\", () => {\n    expect(price(150)).toMatchSnapshot();\n  });\n});\ntest(\"price\", () => {\n  expect(price(90)).toMatchSnapshot(\"cap\");\n});\n";
    assert_eq!(
        strengths("snap-hint-vitest-shared", vitest_shared, &vitest_files)?,
        medium(2)
    );
    Ok(())
}

/// Promote `test/price.test.ts` under `package_root` (which may sit inside a
/// larger tree) and return the assertion strengths.
fn strengths_at(package_root: &Path) -> Vec<OracleStrength> {
    let relative = Path::new("test/price.test.ts");
    let mut tests = extract_tests(relative, PRICE_TEST);
    promote_committed_snapshots(package_root, relative, PRICE_TEST, &mut tests);
    tests
        .iter()
        .flat_map(|test| &test.assertions)
        .filter(|assertion| assertion.matcher == "toMatchSnapshot")
        .map(|assertion| assertion.oracle_strength.clone())
        .collect()
}

const RESOLVER_CONFIG: &str = "module.exports = { snapshotResolver: \"./r.js\" };";

#[test]
fn config_passed_by_path_or_custom_named_stays_medium() -> Result<(), String> {
    let snap = jest_snap(&[("price 1", "140")]);
    for (config, text) in [
        (
            "package.json",
            "{ \"scripts\": { \"test\": \"jest --config config/jest.js\" } }",
        ),
        (
            "package.json",
            "{ \"scripts\": { \"test\": \"jest --config=config/jest.js\" } }",
        ),
        (
            "package.json",
            "{ \"scripts\": { \"test\": \"jest -c config/jest.js\" } }",
        ),
        (
            "package.json",
            "{ \"scripts\": { \"unit\": \"vitest --config vitest.unit.ts\" } }",
        ),
        ("jest.unit.config.js", RESOLVER_CONFIG),
        (
            "vitest.unit.config.ts",
            "export default { test: { update: true } };",
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-by-path",
                PRICE_TEST,
                &[(SNAP_PATH, &snap), (config, text)]
            )?,
            vec![OracleStrength::Medium],
            "{config}: {text}"
        );
    }
    // A custom-named config that overrides nothing and a script without a
    // config flag keep the credit. `-` and `_` stem separators are read the
    // same way as `.` (`jest.unit.config.js`).
    for (config, text) in [
        ("jest.unit.config.js", "module.exports = {};"),
        ("jest_unit.config.js", "module.exports = {};"),
        (
            "package.json",
            "{ \"scripts\": { \"test\": \"jest --ci --coverage\" } }",
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-no-path",
                PRICE_TEST,
                &[(SNAP_PATH, &snap), (config, text)]
            )?,
            vec![OracleStrength::Strong],
            "{config}: {text}"
        );
    }
    // A Vitest custom-named config that overrides nothing keeps the credit.
    // `unit-vitest.config.ts` must mention vitest in the file (the name does
    // not start with `vite`, which is how `mentions_vitest` is set).
    let vitest_snap = format!("{VITEST_HEADER}{}", entry("price 1", "140"));
    let vitest_plain = "import { defineConfig } from \"vitest/config\";\nexport default defineConfig({ test: {} });";
    for name in ["vitest.unit.config.ts", "unit-vitest.config.ts"] {
        assert_eq!(
            strengths(
                "snap-vitest-custom",
                PRICE_TEST,
                &[(SNAP_PATH, &vitest_snap), (name, vitest_plain)]
            )?,
            vec![OracleStrength::Strong],
            "{name}"
        );
    }
    // The same `-` / `_` stems with an override refuse, so the walk did read
    // them (a name the walk skipped would keep Strong).
    assert_eq!(
        strengths(
            "snap-underscore-override",
            PRICE_TEST,
            &[(SNAP_PATH, &snap), ("jest_unit.config.js", RESOLVER_CONFIG)]
        )?,
        vec![OracleStrength::Medium]
    );
    assert_eq!(
        strengths(
            "snap-hyphen-override",
            PRICE_TEST,
            &[
                (SNAP_PATH, &vitest_snap),
                (
                    "unit-vitest.config.ts",
                    "import { defineConfig } from \"vitest/config\";\nexport default defineConfig({ test: { update: true } });"
                )
            ]
        )?,
        vec![OracleStrength::Medium]
    );
    Ok(())
}

/// A package at `packages/app` under a temp tree, with the snapshot and test
/// written, and `marker` (when present) created at the tree's top.
fn monorepo(label: &str, marker: Option<&str>) -> Result<(PathBuf, PathBuf), String> {
    let outer = ts_unique_tempdir(label)?;
    let package_root = outer.join("packages/app");
    let snap = jest_snap(&[("price 1", "140")]);
    ts_write_file(&package_root.join(SNAP_PATH), &snap)?;
    ts_write_file(&package_root.join("test/price.test.ts"), PRICE_TEST)?;
    if let Some(marker) = marker {
        ts_write_file(&outer.join(marker), "x\n")?;
    }
    Ok((outer, package_root))
}

#[test]
fn config_above_the_analysis_root_is_read_up_to_the_repository() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-above-root", Some(".git/HEAD"))?;
    let plain = strengths_at(&package_root);
    let written = ts_write_file(&outer.join("jest.config.js"), RESOLVER_CONFIG);
    let moved = strengths_at(&package_root);
    let _ = std::fs::remove_dir_all(&outer);
    written?;
    assert_eq!(plain, vec![OracleStrength::Strong]);
    assert_eq!(moved, vec![OracleStrength::Medium]);
    Ok(())
}

#[test]
fn directories_above_the_root_stop_at_the_repository_boundary() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-boundary", Some(".git/HEAD"))?;
    let outer = outer.canonicalize().map_err(|err| err.to_string())?;
    let reached = directories_above_root(&package_root, 16);
    // A marker beyond the look-up limit, with the filesystem root also
    // beyond it, leaves the boundary unknown.
    let beyond = directories_above_root(&package_root, 1);
    // The repository top itself has nothing above it to read.
    let top = directories_above_root(&outer, 16);
    let _ = std::fs::remove_dir_all(&outer);
    assert_eq!(reached, Some(vec![outer.join("packages"), outer.clone()]));
    assert_eq!(beyond, None);
    assert_eq!(top, Some(Vec::new()));
    Ok(())
}

/// With no marker anywhere, a walk that reaches the filesystem root within
/// the limit returns every ancestor (nothing above is a repository); one that
/// runs out of limit first has no known boundary.
#[test]
fn walk_without_a_marker_ends_at_the_filesystem_root_or_is_unknown() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-no-marker", None)?;
    let real = package_root.canonicalize().map_err(|err| err.to_string())?;
    let expected: Vec<PathBuf> = real.ancestors().skip(1).map(Path::to_path_buf).collect();
    let all = directories_above_root(&package_root, 4096);
    let short = directories_above_root(&package_root, 1);
    let _ = std::fs::remove_dir_all(&outer);
    // A marker on the machine above the temp dir would end the walk early;
    // either way the filesystem-root case is `Some`, never `None`.
    assert!(all.is_some(), "{all:?}");
    if !expected.iter().any(|dir| dir.join(".git").exists()) {
        assert_eq!(all, Some(expected));
    }
    assert_eq!(short, None);
    Ok(())
}

/// The credit for `test/price.test.ts` under `package_root` when the walk
/// above the root may climb `limit` levels.
fn configs_readable_within(package_root: &Path, limit: usize) -> Option<()> {
    runner_configs_within(package_root, Path::new("test"), limit).map(|_| ())
}

/// RIPR-SPEC-0258 example 7, end to end through the config walk: a monorepo
/// config with a `snapshotResolver` above the root refuses when the walk
/// reaches the repository marker, and refuses too when the marker and the
/// filesystem root are both beyond the look-up limit (boundary unknown).
#[test]
fn config_above_the_root_is_read_only_within_reach_of_the_marker() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-reach", Some(".git/HEAD"))?;
    let written = ts_write_file(&outer.join("jest.config.js"), RESOLVER_CONFIG);
    let reached = configs_readable_within(&package_root, 16);
    let out_of_reach = configs_readable_within(&package_root, 1);
    let _ = std::fs::remove_dir_all(&outer);
    written?;
    assert!(reached.is_none(), "boundary in reach: refuse");
    assert!(out_of_reach.is_none(), "boundary unknown: refuse");
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_analysis_root_reads_the_real_parents() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-root-link", Some(".git/HEAD"))?;
    let link_parent = ts_unique_tempdir("snap-root-link-parent")?;
    let link = link_parent.join("pkg-link");
    let linked = std::os::unix::fs::symlink(&package_root, &link).map_err(|err| err.to_string());
    let plain = strengths_at(&link);
    let written = ts_write_file(&outer.join("jest.config.js"), RESOLVER_CONFIG);
    let moved = strengths_at(&link);
    let _ = std::fs::remove_dir_all(&outer);
    let _ = std::fs::remove_dir_all(&link_parent);
    linked?;
    written?;
    assert_eq!(plain, vec![OracleStrength::Strong]);
    assert_eq!(moved, vec![OracleStrength::Medium]);
    Ok(())
}

#[test]
fn flags_and_keys_that_move_the_runner_config_stay_medium() -> Result<(), String> {
    let snap = jest_snap(&[("price 1", "140")]);
    for text in [
        "{ \"scripts\": { \"test\": \"jest -cconfig/jest.js\" } }",
        "{ \"scripts\": { \"test\": \"jest --rootDir src\" } }",
        "{ \"scripts\": { \"test\": \"vitest --root pkg\" } }",
        "{ \"scripts\": { \"test\": \"vitest -r pkg\" } }",
        "{ \"scripts\": { \"test\": \"vitest --dir pkg\" } }",
        "{ \"scripts\": { \"test\": \"vitest --workspace w.ts\" } }",
        "{ \"jest\": { \"projects\": [\"<rootDir>/a\"] } }",
        "{ \"jest\": { \"rootDir\": \"src\" } }",
    ] {
        assert_eq!(
            strengths(
                "snap-flags",
                PRICE_TEST,
                &[(SNAP_PATH, &snap), ("package.json", text)]
            )?,
            vec![OracleStrength::Medium],
            "{text}"
        );
    }
    // Names that merely contain a runner's letters are not runner configs, so
    // an override-looking word in them does not refuse.
    for name in ["invited.config.json", "service.config.ts"] {
        assert_eq!(
            strengths(
                "snap-not-runner",
                PRICE_TEST,
                &[(SNAP_PATH, &snap), (name, RESOLVER_CONFIG)]
            )?,
            vec![OracleStrength::Strong],
            "{name}"
        );
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_test_directory_stays_medium() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-symlink-dir", Some(".git/HEAD"))?;
    let plain = strengths_at(&package_root);
    // A symlinked analysis root is the user's own checkout path and is kept.
    let root_link = outer.join("pkg-link");
    let root_linked =
        std::os::unix::fs::symlink(&package_root, &root_link).map_err(|err| err.to_string());
    let through_root_link = strengths_at(&root_link);
    // A symlinked directory inside the root is refused.
    let real_test = outer.join("real-test");
    let test_dir = package_root.join("test");
    let swapped = std::fs::rename(&test_dir, &real_test)
        .and_then(|()| std::os::unix::fs::symlink(&real_test, &test_dir))
        .map_err(|err| err.to_string());
    let through_test_link = strengths_at(&package_root);
    let _ = std::fs::remove_dir_all(&outer);
    root_linked?;
    swapped?;
    assert_eq!(plain, vec![OracleStrength::Strong]);
    assert_eq!(through_root_link, vec![OracleStrength::Strong]);
    assert_eq!(through_test_link, vec![OracleStrength::Medium]);
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_snapshots_directory_stays_medium() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-symlink-snapdir", Some(".git/HEAD"))?;
    let plain = strengths_at(&package_root);
    let snapshots = package_root.join("test/__snapshots__");
    let real_snapshots = outer.join("real-snapshots");
    let swapped = std::fs::rename(&snapshots, &real_snapshots)
        .and_then(|()| std::os::unix::fs::symlink(&real_snapshots, &snapshots))
        .map_err(|err| err.to_string());
    let through_link = strengths_at(&package_root);
    let _ = std::fs::remove_dir_all(&outer);
    swapped?;
    assert_eq!(plain, vec![OracleStrength::Strong]);
    assert_eq!(through_link, vec![OracleStrength::Medium]);
    Ok(())
}

/// RIPR-SPEC-0258 example 7: with no repository marker and no filesystem root
/// within the 16-level reach, the boundary is unknown and the credit is
/// medium, end to end through `promote_committed_snapshots`.
#[test]
fn config_above_the_root_without_a_repository_boundary_is_not_read() -> Result<(), String> {
    let outer = ts_unique_tempdir("snap-deep-no-marker")?;
    let mut package_root = outer.clone();
    for level in 0..18 {
        package_root = package_root.join(format!("d{level}"));
    }
    let snap = jest_snap(&[("price 1", "140")]);
    let written = ts_write_file(&package_root.join(SNAP_PATH), &snap)
        .and_then(|()| ts_write_file(&package_root.join("test/price.test.ts"), PRICE_TEST));
    let deep = strengths_at(&package_root);
    // Positive control: the same package with a marker at its top is strong.
    let marked = ts_write_file(&package_root.join(".git/HEAD"), "x\n");
    let with_marker = strengths_at(&package_root);
    let _ = std::fs::remove_dir_all(&outer);
    written?;
    marked?;
    assert_eq!(
        deep,
        vec![OracleStrength::Medium],
        "boundary unknown: medium"
    );
    assert_eq!(with_marker, vec![OracleStrength::Strong]);
    Ok(())
}

/// RIPR-SPEC-0258 / #8768: a runner config that names another config
/// (`projects`, `workspace`, or `root`) is not walked, so the reading
/// refuses. A `rootDir` / `<rootDir>` mention is not that key: a broad
/// `root` substring would refuse the TypeScript verdict corpus alias and
/// monorepo subjects.
#[test]
fn runner_config_that_delegates_stays_medium() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    let vitest = format!("{VITEST_HEADER}{}", entry("price 1", "140"));
    for (config, text, snap) in [
        (
            "jest.config.js",
            "module.exports = { projects: [\"<rootDir>/config/app.jest.js\"] };",
            &jest,
        ),
        (
            "jest.config.js",
            "module.exports = { \"projects\": [\"<rootDir>/config/app.jest.js\"] };",
            &jest,
        ),
        (
            "vitest.config.ts",
            "export default { test: { workspace: [\"./packages/*\"] } };",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "export default { workspace: [\"./packages/*\"] };",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "export default { test: { root: \"./pkg\" } };",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "export default { root: \"./pkg\" };",
            &vitest,
        ),
        (
            "vite.config.ts",
            "export default { test: { root: \"./pkg\" } };",
            &vitest,
        ),
        (
            "jest.config.js",
            "const projects = [\"<rootDir>/config/app.jest.js\"];\nmodule.exports = { projects };",
            &jest,
        ),
        (
            "vitest.config.ts",
            "const workspace = [\"./packages/*\"];\nexport default { workspace };",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "const root = \"./pkg\";\nexport default { root };",
            &vitest,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-delegate",
                PRICE_TEST,
                &[(SNAP_PATH, snap), (config, text)]
            )?,
            vec![OracleStrength::Medium],
            "{config}: {text}"
        );
    }
    // `<rootDir>` in a mapper, and Jest's `rootDir` key, do not delegate to
    // another config file. Matching the `root` substring would refuse these.
    for (config, text) in [
        (
            "jest.config.js",
            "module.exports = { moduleNameMapper: { \"^@/(.*)$\": \"<rootDir>/src/$1\" } };",
        ),
        ("jest.config.js", "module.exports = { rootDir: \"src\" };"),
    ] {
        assert_eq!(
            strengths(
                "snap-rootdir",
                PRICE_TEST,
                &[(SNAP_PATH, &jest), (config, text)]
            )?,
            vec![OracleStrength::Strong],
            "{config}: {text}"
        );
    }
    Ok(())
}

/// A `.git` *file* (worktree `gitdir:` pointer) is a repository boundary,
/// the same as a `.git` directory. A parent config above that file is not
/// read.
#[test]
fn git_file_is_a_repository_boundary() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-git-file", None)?;
    let written = ts_write_file(
        &package_root.join(".git"),
        "gitdir: ../.git/worktrees/app\n",
    )
    .and_then(|()| ts_write_file(&outer.join("jest.config.js"), RESOLVER_CONFIG));
    let above = directories_above_root(&package_root, 16);
    let got = strengths_at(&package_root);
    let _ = std::fs::remove_dir_all(&outer);
    written?;
    assert_eq!(
        above,
        Some(Vec::new()),
        ".git file at the analysis root: nothing above is read"
    );
    assert_eq!(
        got,
        vec![OracleStrength::Strong],
        "parent snapshotResolver stays unseen when .git is a file at the root"
    );
    Ok(())
}

/// #8768: a computed key (`["projects"]:`, `` [`workspace`]: ``) or a member
/// assignment (`config.projects = ...`, `config.test["root"] = ...`) names the
/// same keys as the plain spellings, so a config using one is not walked and
/// the reading refuses. A `const root = ...` declaration and Jest's
/// `roots` option are not those keys and keep the credit.
#[test]
fn computed_and_member_spellings_of_delegating_keys_stay_medium() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    let vitest = format!("{VITEST_HEADER}{}", entry("price 1", "140"));
    for (config, text, snap) in [
        (
            "jest.config.js",
            "module.exports = { [\"projects\"]: [\"<rootDir>/config/app.jest.js\"] };",
            &jest,
        ),
        (
            "jest.config.js",
            "module.exports = { ['projects'] : [\"<rootDir>/config/app.jest.js\"] };",
            &jest,
        ),
        (
            "jest.config.js",
            "const config = {};\nconfig.projects = [\"<rootDir>/config/app.jest.js\"];\nmodule.exports = config;",
            &jest,
        ),
        (
            "vitest.config.ts",
            "export default { test: { [`workspace`]: [\"./packages/*\"] } };",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "const config: any = { test: {} };\nconfig.test[\"root\"] = \"./pkg\";\nexport default config;",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "export default { test: { ['update']: true } };",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "const config: any = { test: {} };\nconfig.test.update = true;\nexport default config;",
            &vitest,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-computed-key",
                PRICE_TEST,
                &[(SNAP_PATH, snap), (config, text)]
            )?,
            vec![OracleStrength::Medium],
            "{config}: {text}"
        );
    }
    // Not those keys: a plain declaration, Jest's own `roots`, an unrelated
    // bracket member and a comparison.
    for (config, text, snap) in [
        (
            "vitest.config.ts",
            "const root = process.cwd();\nexport default { test: { include: [root + \"/a.test.ts\"] } };",
            &vitest,
        ),
        (
            "jest.config.js",
            "module.exports = { roots: [\"<rootDir>/src\"], [\"testMatch\"]: [\"**/*.test.ts\"] };",
            &jest,
        ),
        (
            "vitest.config.ts",
            "const config: any = { test: {} };\nconfig.test[\"include\"] = [\"a\"];\nexport default config;",
            &vitest,
        ),
        (
            "jest.config.js",
            "module.exports = { verbose: process.env.root == \"x\" };",
            &jest,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-computed-control",
                PRICE_TEST,
                &[(SNAP_PATH, snap), (config, text)]
            )?,
            vec![OracleStrength::Strong],
            "{config}: {text}"
        );
    }
    Ok(())
}

/// #8768: a `package.json` script puts the `-u` flag after whitespace that
/// the JSON text spells as an escape (`"jest\t-u"`), and the update flag
/// still rewrites snapshots, so the reading refuses. A script with no `-u`
/// flag keeps the credit.
#[test]
fn json_escaped_whitespace_before_the_update_flag_stays_medium() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    for script in [
        "jest\\t-u",
        "jest\\n-u",
        "jest\\r-u",
        "jest\\u0020-u",
        "jest\\u0009-u",
        "jest -u",
    ] {
        let package = format!("{{ \"scripts\": {{ \"test\": \"{script}\" }} }}");
        assert_eq!(
            strengths(
                "snap-escaped-update",
                PRICE_TEST,
                &[(SNAP_PATH, &jest), ("package.json", &package)]
            )?,
            vec![OracleStrength::Medium],
            "{package}"
        );
    }
    for script in ["jest --ci", "jest --ci --silent-u"] {
        let package = format!("{{ \"scripts\": {{ \"test\": \"{script}\" }} }}");
        assert_eq!(
            strengths(
                "snap-escaped-update-control",
                PRICE_TEST,
                &[(SNAP_PATH, &jest), ("package.json", &package)]
            )?,
            vec![OracleStrength::Strong],
            "{package}"
        );
    }
    Ok(())
}

/// #8768: a submodule's `.git` file (`gitdir: ../../.git/modules/app`) is not
/// the top of the repository whose runner configs reach its tests, so the
/// walk continues to the superproject and reads a parent
/// `snapshotResolver`.
#[test]
fn submodule_git_file_does_not_end_the_walk() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-submodule", Some(".git/HEAD"))?;
    let written = ts_write_file(
        &package_root.join(".git"),
        "gitdir: ../../.git/modules/app\n",
    )
    .and_then(|()| ts_write_file(&outer.join("jest.config.js"), RESOLVER_CONFIG));
    let outer_real = outer.canonicalize().map_err(|err| err.to_string())?;
    let above = directories_above_root(&package_root, 16);
    let got = strengths_at(&package_root);
    // The same tree without the parent override reads strong: the walk
    // climbed to the superproject and found nothing there.
    let cleaned = std::fs::remove_file(outer.join("jest.config.js")).map_err(|err| err.to_string());
    let clean = strengths_at(&package_root);
    let _ = std::fs::remove_dir_all(&outer);
    written?;
    cleaned?;
    assert_eq!(above, Some(vec![outer_real.join("packages"), outer_real]));
    assert_eq!(
        got,
        vec![OracleStrength::Medium],
        "the superproject's snapshotResolver is read through the submodule"
    );
    assert_eq!(clean, vec![OracleStrength::Strong]);
    Ok(())
}

/// A submodule whose path is `packages/worktrees` has a `.git/modules/worktrees`
/// gitdir; it is not a worktree, so the superproject's `snapshotResolver`
/// still applies.
#[test]
fn submodule_named_worktrees_still_reads_the_superproject() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-submodule-worktrees", Some(".git/HEAD"))?;
    let written = ts_write_file(
        &package_root.join(".git"),
        "gitdir: ../../.git/modules/worktrees\n",
    )
    .and_then(|()| ts_write_file(&outer.join("jest.config.js"), RESOLVER_CONFIG));
    let got = strengths_at(&package_root);
    let _ = std::fs::remove_dir_all(&outer);
    written?;
    assert_eq!(got, vec![OracleStrength::Medium]);
    Ok(())
}

/// Whitespace inside computed keys and bracket member assignments does not
/// hide a delegating or rewriting config key.
#[test]
fn spaced_bracket_keys_are_still_seen() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    for (label, config, text) in [
        (
            "snap-spaced-projects",
            "jest.config.js",
            "module.exports = { [ \"projects\" ]: [\"./nested.config.js\"] };",
        ),
        (
            "snap-spaced-update",
            "vitest.config.js",
            "const config = {}; config[ \"update\" ] = true; module.exports = config;",
        ),
        (
            "snap-spaced-dot",
            "vitest.config.js",
            "const config = {}; config .update = true; module.exports = config;",
        ),
    ] {
        assert_eq!(
            strengths(label, PRICE_TEST, &[(SNAP_PATH, &jest), (config, text)])?,
            vec![OracleStrength::Medium],
            "{config}: {text}"
        );
    }
    Ok(())
}

/// Only a regular `.git` file whose `gitdir:` target is a submodule's module
/// directory is skipped; every other pointer, and an unreadable one, ends the
/// walk at the analysis root.
#[test]
fn only_a_submodule_pointer_is_not_a_boundary() -> Result<(), String> {
    for (label, pointer, ends_walk) in [
        ("snap-ptr-worktree", "gitdir: ../.git/worktrees/app\n", true),
        (
            "snap-ptr-checkout-under-modules",
            "gitdir: /src/modules/project/.git/worktrees/review\n",
            true,
        ),
        (
            "snap-ptr-checkout-under-modules-windows",
            // Split so the local-context gate does not read a drive root.
            concat!(
                "gitdir: C:",
                "\\src\\modules\\project\\.git\\worktrees\\review\n"
            ),
            true,
        ),
        (
            "snap-ptr-checkout-named-modules",
            "gitdir: ../.git/worktrees/modules\n",
            true,
        ),
        ("snap-ptr-garbage", "not a pointer\n", true),
        ("snap-ptr-empty", "", true),
        (
            "snap-ptr-modules-name",
            "gitdir: ../modules-dir/app\n",
            true,
        ),
        // Indistinguishable from a submodule at the path `app/worktrees/w`;
        // reading as a submodule only withholds credit, never adds it.
        (
            "snap-ptr-modules-app-worktrees-w",
            "gitdir: ../.git/modules/app/worktrees/w\n",
            false,
        ),
        (
            "snap-ptr-submodule-named-worktrees",
            "gitdir: ../../.git/modules/worktrees\n",
            false,
        ),
        (
            "snap-ptr-submodule",
            "gitdir: ../../.git/modules/app\n",
            false,
        ),
        (
            "snap-ptr-submodule-backslash",
            "gitdir: ..\\..\\.git\\modules\\app\n",
            false,
        ),
    ] {
        let (outer, package_root) = monorepo(label, Some(".git/HEAD"))?;
        let written = ts_write_file(&package_root.join(".git"), pointer);
        let above = directories_above_root(&package_root, 16);
        let _ = std::fs::remove_dir_all(&outer);
        written?;
        assert_eq!(above == Some(Vec::new()), ends_walk, "{label}: {above:?}");
    }
    Ok(())
}

#[test]
fn separate_git_directory_requires_both_worktree_records() -> Result<(), String> {
    let (outer, package_root) = monorepo("snap-separate-git-dir", Some(".git/HEAD"))?;
    let marker = package_root.join(".git");
    let admin = outer.join("modules/admin/worktrees/review");
    ts_write_file(&marker, "gitdir: ../../modules/admin/worktrees/review\n")?;
    let walk_stops_here = || directories_above_root(&package_root, 16) == Some(Vec::new());
    assert!(!walk_stops_here());
    ts_write_file(&admin.join("gitdir"), &marker.display().to_string())?;
    assert!(!walk_stops_here());
    ts_write_file(&admin.join("commondir"), "../..\n")?;
    assert!(walk_stops_here());
    ts_write_file(&admin.join("gitdir"), "../../../../.git/HEAD\n")?;
    assert!(!walk_stops_here());
    ts_write_file(&admin.join("gitdir"), "../../../../packages/app/.git\n")?;
    assert!(walk_stops_here());
    ts_write_file(&admin.join("commondir"), "../wrong\n")?;
    assert!(!walk_stops_here());
    let _ = std::fs::remove_dir_all(&outer);
    Ok(())
}

/// Git preserves a previously linked checkout when adding it as a submodule.
#[test]
fn registered_worktree_reads_the_superproject_config_after_becoming_a_gitlink() -> Result<(), String>
{
    if git_selector_env_present() {
        return Ok(());
    }
    let temp = ts_unique_tempdir("snap-registered-gitlink")?;
    let source = temp.join("source");
    let outer = temp.join("super");
    let admin = temp.join("modules/admin");
    let checkout = outer.join("packages/app");
    for dir in [
        &source,
        &outer,
        &temp.join("modules"),
        &outer.join("packages"),
    ] {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    fixture_git(
        &source,
        &[
            "init",
            "--separate-git-dir",
            admin.to_str().ok_or("admin path")?,
        ],
    )?;
    ts_write_file(&source.join("test/price.test.ts"), PRICE_TEST)?;
    ts_write_file(&source.join(SNAP_PATH), &jest_snap(&[("price 1", "140")]))?;
    fixture_git(&source, &["add", "."])?;
    fixture_git(
        &source,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "snapshot",
        ],
    )?;
    fixture_git(&outer, &["init"])?;
    ts_write_file(&outer.join("jest.config.js"), RESOLVER_CONFIG)?;
    fixture_git(&outer, &["add", "jest.config.js"])?;
    fixture_git(
        &source,
        &[
            "worktree",
            "add",
            "--detach",
            checkout.to_str().ok_or("checkout path")?,
        ],
    )?;
    let standalone = strengths_at(&checkout);
    fixture_git(
        &outer,
        &[
            "submodule",
            "add",
            source.to_str().ok_or("source path")?,
            "packages/app",
        ],
    )?;
    let registered = strengths_at(&checkout);
    std::fs::write(outer.join(".git/index"), b"invalid index")
        .map_err(|error| error.to_string())?;
    let unknown = strengths_at(&checkout);
    let _ = std::fs::remove_dir_all(&temp);
    assert_eq!(standalone, vec![OracleStrength::Strong]);
    assert_eq!(registered, vec![OracleStrength::Medium]);
    assert_eq!(unknown, vec![OracleStrength::Medium]);
    Ok(())
}

/// An old-form submodule retains its own .git directory. A nested clone
/// without a gitlink remains independent even when its parent has a config.
#[test]
fn nested_clone_reads_the_superproject_while_the_gitlink_is_recorded() -> Result<(), String> {
    if git_selector_env_present() {
        return Ok(());
    }
    let commit = |root: &Path| {
        fixture_git(
            root,
            &[
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "snapshot",
            ],
        )
    };
    let outer = ts_unique_tempdir("snap-vendored")?;
    fixture_git(&outer, &["init"])?;
    ts_write_file(&outer.join("jest.config.js"), RESOLVER_CONFIG)?;
    fixture_git(&outer, &["add", "jest.config.js"])?;
    let checkout = outer.join("vendor/app");
    std::fs::create_dir_all(outer.join("vendor")).map_err(|e| e.to_string())?;
    let source = snapshot_repo("snap-vendored-source", true, false)?;
    commit(&source)?;
    std::fs::rename(&source, &checkout).map_err(|e| e.to_string())?;
    let standalone = strengths_at(&checkout);
    fixture_git(&outer, &["add", "vendor/app"])?;
    let staged = strengths_at(&checkout);
    commit(&outer)?;
    let recorded = strengths_at(&checkout);
    fixture_git(&outer, &["rm", "--cached", "vendor/app"])?;
    fixture_git(&outer, &["config", "diff.ignoreSubmodules", "all"])?;
    let staged_removal = strengths_at(&checkout);
    commit(&outer)?;
    let independent = strengths_at(&checkout);
    let _ = std::fs::remove_dir_all(&outer);
    assert_eq!(standalone, vec![OracleStrength::Strong]);
    assert_eq!(staged, vec![OracleStrength::Medium]);
    assert_eq!(recorded, vec![OracleStrength::Medium]);
    assert_eq!(staged_removal, vec![OracleStrength::Medium]);
    assert_eq!(independent, vec![OracleStrength::Strong]);
    Ok(())
}

/// #8768 review: a comment between a key and its `:` / `=`, and the compound
/// member assignments (`||=`, `??=`, `&&=`, `+=`), still name the key, so the
/// config reads medium. Comparisons and unrelated keys keep the credit.
#[test]
fn comments_and_compound_assignments_do_not_hide_a_key() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    let vitest = format!("{VITEST_HEADER}{}", entry("price 1", "140"));
    for (config, text, snap) in [
        (
            "jest.config.js",
            "module.exports = { projects /* x */ : [\"./nested.config.js\"] };",
            &jest,
        ),
        (
            "jest.config.js",
            "module.exports = { projects // c\n : [\"./nested.config.js\"] };",
            &jest,
        ),
        (
            "vitest.config.ts",
            "export default { test: { update // c\n : true } };",
            &vitest,
        ),
        (
            "jest.config.js",
            "const config = {};\nconfig.projects /* x */ = [\"./n.js\"];\nmodule.exports = config;",
            &jest,
        ),
        (
            "jest.config.js",
            "const config = {};\nconfig. /* x */ projects = [\"./n.js\"];\nmodule.exports = config;",
            &jest,
        ),
        (
            "jest.config.js",
            "const config = {};\nconfig.projects ||= [\"./n.js\"];\nmodule.exports = config;",
            &jest,
        ),
        (
            "jest.config.js",
            "const config = {};\nconfig.projects ??= [\"./n.js\"];\nmodule.exports = config;",
            &jest,
        ),
        (
            "jest.config.js",
            "const config = {};\nconfig.projects += [\"./n.js\"];\nmodule.exports = config;",
            &jest,
        ),
        (
            "vitest.config.ts",
            "const config: any = { test: {} };\nconfig.test.update ||= true;\nexport default config;",
            &vitest,
        ),
        (
            "vitest.config.ts",
            "const config: any = { test: {} };\nconfig.test[\"update\"] /* c */ ??= true;\nexport default config;",
            &vitest,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-trivia-key",
                PRICE_TEST,
                &[(SNAP_PATH, snap), (config, text)]
            )?,
            vec![OracleStrength::Medium],
            "{config}: {text}"
        );
    }
    // Not assignments of those keys: comparisons, arrows, other members.
    for (config, text, snap) in [
        (
            "jest.config.js",
            "module.exports = { verbose: process.env.projects === \"x\" };",
            &jest,
        ),
        (
            "jest.config.js",
            "const config = {};\nconfig.rootDir ||= \"src\";\nmodule.exports = config;",
            &jest,
        ),
        (
            "jest.config.js",
            "const config = {};\nconfig.projectList ??= [];\nmodule.exports = config;",
            &jest,
        ),
        (
            "vitest.config.ts",
            "const config: any = { test: {} };\nconfig.test.include ||= [\"a\"];\nexport default config;",
            &vitest,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-trivia-control",
                PRICE_TEST,
                &[(SNAP_PATH, snap), (config, text)]
            )?,
            vec![OracleStrength::Strong],
            "{config}: {text}"
        );
    }
    Ok(())
}

/// RIPR-SPEC-0258 / #9951: decode JSON Unicode escapes before looking for
/// command flags, including mixed-case hex, encoded flags and shell quotes.
#[test]
fn unicode_json_update_flags_stay_medium() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    let mut mismatches = Vec::new();
    for script in [
        r"jest\u000A-u",
        r"jest\u000D-u",
        r"jest\u000a-\u0075",
        r"jest\u0020\u002Du",
        r"jest -\u0075",
        r"jest \u002d\u0075",
        r"jest\u0022-u\u0022",
        r"jest\u0027-u\u0027",
        r"jest \u002di\u0075",
        r"jest \u002d\u002dupdate",
    ] {
        let package = format!(r#"{{"scripts":{{"test":"{script}"}}}}"#);
        let parsed: serde_json::Value = serde_json::from_str(&package)
            .map_err(|err| format!("invalid package fixture {package}: {err}"))?;
        assert!(parsed["scripts"]["test"].as_str().is_some());
        let got = strengths(
            "snap-unicode-update",
            PRICE_TEST,
            &[(SNAP_PATH, &jest), ("package.json", &package)],
        )?;
        if got != vec![OracleStrength::Medium] {
            mismatches.push(format!("{package}: expected medium, got {got:?}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}

/// #9951: config-path detection consumes the same decoded command text.
#[test]
fn unicode_json_config_flag_separators_stay_medium() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    let mut mismatches = Vec::new();
    for script in [
        r"jest\u000A--config cfg/jest.js",
        r"jest\u000D--rootDir src",
        r"jest --config\u000Acfg/jest.js",
        r"jest --config\u000Dcfg/jest.js",
        r"jest \u002d\u002dconfig cfg/jest.js",
        r"jest\u0022--config\u0022 cfg/jest.js",
        r"jest\u0027-c\u0027 cfg/jest.js",
    ] {
        let package = format!(r#"{{"scripts":{{"test":"{script}"}}}}"#);
        let parsed: serde_json::Value = serde_json::from_str(&package)
            .map_err(|err| format!("invalid package fixture {package}: {err}"))?;
        assert!(parsed["scripts"]["test"].as_str().is_some());
        let got = strengths(
            "snap-unicode-config",
            PRICE_TEST,
            &[(SNAP_PATH, &jest), ("package.json", &package)],
        )?;
        if got != vec![OracleStrength::Medium] {
            mismatches.push(format!("{package}: expected medium, got {got:?}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}

/// #9951 negative controls: a JSON-escaped backslash is literal command
/// text, including one produced by a Unicode escape; never decode it twice.
#[test]
fn unicode_json_literal_escapes_keep_snapshot_credit() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    let mut mismatches = Vec::new();
    for script in [
        r"jest\\u000A-u",
        r"jest\\u000D-u",
        r"jest\\n-u",
        r"jest \\u002d\\u0075",
        r"jest\\u0022-u\\u0022",
        r"jest\u005cu000A-u",
        r"jest -\u005cu0075",
        r"jest\\u000A--config=cfg/jest.js",
        r"jest\u005cu000D--rootDir src",
        r"jest --ci\u000A--runInBand",
        r"jest \u002d\u002dci",
        r"jest\uD83D\uDE00-u",
    ] {
        let package = format!(r#"{{"scripts":{{"test":"{script}"}}}}"#);
        let parsed: serde_json::Value = serde_json::from_str(&package)
            .map_err(|err| format!("invalid package fixture {package}: {err}"))?;
        assert!(parsed["scripts"]["test"].as_str().is_some());
        let got = strengths(
            "snap-unicode-literal",
            PRICE_TEST,
            &[(SNAP_PATH, &jest), ("package.json", &package)],
        )?;
        if got != vec![OracleStrength::Strong] {
            mismatches.push(format!("{package}: expected strong, got {got:?}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}

/// #8768 review: a `package.json` script that quotes the update flag
/// (`'-u'`, JSON `\"-u\"`), bundles it (`-iu`), or separates a config flag
/// with a JSON-escaped tab refuses. Flag-free scripts keep the credit.
#[test]
fn quoted_combined_and_escaped_script_flags_stay_medium() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    for script in [
        "jest '-u'",
        "jest \\\"-u\\\"",
        "jest -iu",
        "jest -ui",
        "jest --ci -iu",
        "jest\\t--config\\tcfg/x.js",
        "jest\\n-c\\tcfg/x.js",
        "jest\\t--projects\\ta",
        "jest \\\"--config\\\" cfg/x.js",
    ] {
        let package = format!("{{ \"scripts\": {{ \"test\": \"{script}\" }} }}");
        assert_eq!(
            strengths(
                "snap-script-flags",
                PRICE_TEST,
                &[(SNAP_PATH, &jest), ("package.json", &package)]
            )?,
            vec![OracleStrength::Medium],
            "{package}"
        );
    }
    for script in [
        "jest --ci",
        "jest --ci --silent-u",
        "jest --ci\\t--runInBand",
        "eslint-plugin-unicorn --ci",
        "jest -w 2 --ci",
    ] {
        let package = format!("{{ \"scripts\": {{ \"test\": \"{script}\" }} }}");
        assert_eq!(
            strengths(
                "snap-script-flags-control",
                PRICE_TEST,
                &[(SNAP_PATH, &jest), ("package.json", &package)]
            )?,
            vec![OracleStrength::Strong],
            "{package}"
        );
    }
    Ok(())
}

/// `true` when a git hook (or wrapper) exported a repository selector. The
/// tracked-file check reports "unknown" then (it must not answer for another
/// repository), and the fixture repositories below would be created in the
/// wrong place, so the tests that need real tracking return early.
fn git_selector_env_present() -> bool {
    [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some())
}

/// Run `git` in `root` for a test fixture.
fn fixture_git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = crate::git::run_git_output_with_deadline(
        root,
        args,
        Some(std::time::Duration::from_mins(1)),
    )?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {} failed: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// A real repository holding the price test and its `.snap` file. `track`
/// stages the snapshot (tracked by the index); `ignore` lists `*.snap` in
/// `.gitignore` first.
fn snapshot_repo(label: &str, track: bool, ignore: bool) -> Result<PathBuf, String> {
    let root = ts_unique_tempdir(label)?;
    fixture_git(&root, &["init", "--initial-branch=main"])?;
    ts_write_file(&root.join("test/price.test.ts"), PRICE_TEST)?;
    ts_write_file(&root.join(SNAP_PATH), &jest_snap(&[("price 1", "140")]))?;
    if ignore {
        ts_write_file(&root.join(".gitignore"), "*.snap\n")?;
        fixture_git(&root, &["add", ".gitignore"])?;
    }
    fixture_git(&root, &["add", "test/price.test.ts"])?;
    if track {
        fixture_git(&root, &["add", "--force", SNAP_PATH])?;
    }
    Ok(root)
}

/// #7708 item 3: a `--worktree` run installs no overlay, so a `.snap` file
/// that the repository does not track (untracked, or ignored) is a local file
/// CI never sees, and its entry no longer pins the value. A tracked file
/// (committed or staged) keeps the credit.
#[test]
fn untracked_or_ignored_snapshot_file_stays_medium() -> Result<(), String> {
    if git_selector_env_present() {
        return Ok(());
    }
    for (label, track, ignore, expected) in [
        ("snap-tracked", true, false, OracleStrength::Strong),
        ("snap-untracked", false, false, OracleStrength::Medium),
        ("snap-ignored", false, true, OracleStrength::Medium),
        // Force-added despite `.gitignore`: the repository tracks it.
        (
            "snap-ignored-but-tracked",
            true,
            true,
            OracleStrength::Strong,
        ),
    ] {
        let root = snapshot_repo(label, track, ignore)?;
        let got = strengths_at(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(got, vec![expected], "{label}");
    }
    Ok(())
}

/// With no repository at all (an export, or a tree git cannot read) the
/// `.snap` file is read as before; the tracked check only refuses when the
/// repository positively lists its snapshot files without this one.
#[test]
fn snapshot_file_outside_a_repository_is_read_as_before() -> Result<(), String> {
    let root = ts_unique_tempdir("snap-no-repo")?;
    ts_write_file(&root.join("test/price.test.ts"), PRICE_TEST)?;
    ts_write_file(&root.join(SNAP_PATH), &jest_snap(&[("price 1", "140")]))?;
    ts_write_file(&root.join(".git/HEAD"), "x\n")?;
    let got = strengths_at(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(got, vec![OracleStrength::Strong]);
    Ok(())
}

/// #7708 item 5: the config walk and the tracked-file list are memoized for
/// one analysis run. Inside a `DirectoryModuleCacheScope` a config edited
/// between two test files is not re-read, while outside any scope, and in a
/// later scope, the files are read again, so no verdict leaks across runs.
#[test]
fn config_walk_and_tracked_list_are_memoized_per_run_only() -> Result<(), String> {
    if git_selector_env_present() {
        return Ok(());
    }
    let root = snapshot_repo("snap-memo", true, false)?;
    ts_write_file(&root.join("jest.config.js"), "module.exports = {};")?;
    let (first, cached_config, cached_tracked) = {
        let _run = DirectoryModuleCacheScope::open();
        let first = strengths_at(&root);
        ts_write_file(&root.join("jest.config.js"), RESOLVER_CONFIG)?;
        fixture_git(&root, &["rm", "--cached", "-q", SNAP_PATH])?;
        // The edited config and the untracked snapshot are both unseen.
        (first, strengths_at(&root), strengths_at(&root))
    };
    let unscoped = strengths_at(&root);
    let next_run = {
        let _run = DirectoryModuleCacheScope::open();
        strengths_at(&root)
    };
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(first, vec![OracleStrength::Strong]);
    assert_eq!(cached_config, vec![OracleStrength::Strong], "memoized");
    assert_eq!(cached_tracked, vec![OracleStrength::Strong], "memoized");
    assert_eq!(unscoped, vec![OracleStrength::Medium], "no scope, no cache");
    assert_eq!(next_run, vec![OracleStrength::Medium], "a new run re-reads");
    Ok(())
}

/// The memo keys include the directory, so a refusing ancestor is shared by
/// every test directory beneath it and a clean sibling is not refused by it.
#[test]
fn memoized_config_verdict_is_per_directory() -> Result<(), String> {
    let root = ts_unique_tempdir("snap-memo-dirs")?;
    ts_write_file(&root.join(".git/HEAD"), "x\n")?;
    ts_write_file(&root.join("a/jest.config.js"), RESOLVER_CONFIG)?;
    ts_write_file(&root.join("b/jest.config.js"), "module.exports = {};")?;
    let (a_first, b, a_again) = {
        let _run = DirectoryModuleCacheScope::open();
        let walk = |dir: &str| runner_configs_within(&root, Path::new(dir), 16).is_some();
        (walk("a"), walk("b"), walk("a"))
    };
    let _ = std::fs::remove_dir_all(&root);
    assert!(!a_first, "a refuses");
    assert!(b, "b is clean");
    assert!(!a_again, "a still refuses from the memo");
    Ok(())
}

/// A repository that tracks nothing under the analysis root (a scratch copy,
/// a repository with nothing staged yet) cannot say which snapshot files CI
/// would see, so the file is read as before; once any file under the root is
/// tracked, an untracked snapshot file refuses.
#[test]
fn repository_tracking_nothing_under_root_is_unknown() -> Result<(), String> {
    if git_selector_env_present() {
        return Ok(());
    }
    let root = ts_unique_tempdir("snap-nothing-tracked")?;
    fixture_git(&root, &["init", "--initial-branch=main"])?;
    ts_write_file(&root.join("test/price.test.ts"), PRICE_TEST)?;
    ts_write_file(&root.join(SNAP_PATH), &jest_snap(&[("price 1", "140")]))?;
    let nothing_tracked = strengths_at(&root);
    fixture_git(&root, &["add", "test/price.test.ts"])?;
    let something_tracked = strengths_at(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(nothing_tracked, vec![OracleStrength::Strong]);
    assert_eq!(something_tracked, vec![OracleStrength::Medium]);
    Ok(())
}

/// #10139: a `projects` array whose elements are all inline object literals
/// names no other config, so the walk reads the committed entry. A path,
/// glob, identifier, spread or call element, a project that sets
/// `rootDir`/`roots`/`root`, a second `projects`, a template placeholder and
/// a member assignment keep the reading at medium.
#[test]
fn vitest_string_values_are_not_keys_but_real_keys_still_refuse() -> Result<(), String> {
    let vitest = format!("{VITEST_HEADER}{}", entry("price 1", "140"));
    for (config, text, expected) in [
        (
            "vitest.config.ts",
            "export default { test: { name: \"root\" } };",
            OracleStrength::Strong,
        ),
        (
            "vitest.config.ts",
            "export default { test: { root: \"./x\" } };",
            OracleStrength::Medium,
        ),
        (
            "vitest.config.ts",
            "export default { test: { \"root\": \"./x\" } };",
            OracleStrength::Medium,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-vitest-string-values",
                PRICE_TEST,
                &[(SNAP_PATH, &vitest), (config, text)]
            )?,
            vec![expected],
            "{config}: {text}"
        );
    }
    Ok(())
}

#[test]
fn plain_inline_projects_keep_the_credit_and_every_other_spelling_refuses() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    for (text, expected) in [
        (
            "module.exports = { projects: [{ displayName: \"projects\" }] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { projects: [{ displayName: \"a...b\" }] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { projects: [{ displayName: \"my root\", name: 'workspace' }] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { displayName: \"root\", testEnvironment: \"node\" };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { name: `it's`, root: ', x' };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { re: /'/, root: ', x' };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { name: \"a\\\"b\", root: \"./other\" };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { k: a ? /\"/ : 1, projects: ['./o'], sep: \",\", z: '\"', w: 1, q: ' };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: \"\u{2028}\u{2028}\u{2028}\u{2028}\", x: 1 }, { rootDir: 'x' }] };",
            OracleStrength::Medium,
        ),
        (
            "Object.defineProperty(module.exports, 'root', { value: './other' });",
            OracleStrength::Medium,
        ),
        (
            "const k = 'projects', v = 1; module.exports = { v };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: \"projects\" }], projects: [\"./other\"] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: \"a\", \"root\": \"./other\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: \"a\", [\"root\"]: \"./other\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: \"unit\", preset: \"ts-jest\", testMatch: [\"<rootDir>/test/**/*.test.ts\"] }] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { projects: [ // two\n  { displayName: \"a\" }, /* b */ { displayName: \"b\" },\n] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { projects: [\"<rootDir>/config/app.jest.js\"] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ root: \"x\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ workspace: \"x\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: \"a\" }].concat([\"./other\"]) };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: \"a\" }].map(load) };",
            OracleStrength::Medium,
        ),
        (
            "const base = {};\nmodule.exports = { projects: [{ ...base, displayName: \"a\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ ...require(\"./base\") }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: load(\"a\") }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ preset: \"./preset.js\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ ['preset']: \"../x\" }] };",
            OracleStrength::Medium,
        ),
        (
            "const preset = \"../x\";\nmodule.exports = { projects: [{ preset }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ preset: base }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ preset: \"ts-jest\" }], testTimeout: 5000 };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { projects: [{ preset: \"ts-jest/presets/js-with-ts\" }] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { projects: [{ displayName: \"a\", globals: { tag: /a(b)[)/]/i } }] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { projects: [{ globals: { tag: /a(b)/ }, rootDir: \"pkg\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ globals: { tag: /a(b) } }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ globals: { tag: f(/a/) } }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{}], // first\r projects: [\"./other.config.js\"] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{}], // first\u{2028} projects: [\"./other.config.js\"] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{}], // first\u{2029} projects: [\"./other.config.js\"] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ globals: { tag: /a(b)\r/ } }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ preset: \"ts-jest\" && \"./custom-preset.js\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ preset: \"ts-jest\" + \"/../../p.js\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ preset: \"ts-jest\" , displayName: \"a\" }] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { projects: [{ preset: \"review-snapshot-preset\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ preset: \"@scope/jest-preset\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ preset: \"ts-jest/../evil\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { \"projects\": [{ displayName: \"unit\" }] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { 'projects': [{ displayName: 'unit' }] };",
            OracleStrength::Strong,
        ),
        (
            "// unit projects\nmodule.exports = { projects: [{ displayName: \"unit\" }] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { \"projects\": [\"<rootDir>/pkg\"] };",
            OracleStrength::Medium,
        ),
        (
            "/* projects: [] */ module.exports = { projects: [\"<rootDir>/pkg\"] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: \"a\" }] }; // trailing",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { projects: [{ displayName: \"a\" }, \"<rootDir>/pkg\"] };",
            OracleStrength::Medium,
        ),
        (
            "const unit = {};\nmodule.exports = { projects: [unit] };",
            OracleStrength::Medium,
        ),
        (
            "const unit = {};\nmodule.exports = { projects: [{ displayName: \"a\" }, ...[unit]] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ rootDir: \"pkg\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ roots: [\"<rootDir>/pkg\"] }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: `a${dir}` }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{}], other: { projects: [{}] } };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{}], workspace: \"./packages\" };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ snapshotResolver: \"<rootDir>/r.js\" }] };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { projects: [{ displayName: \"a\" ",
            OracleStrength::Medium,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-inline-projects",
                PRICE_TEST,
                &[(SNAP_PATH, &jest), ("jest.config.js", text)]
            )?,
            vec![expected],
            "{text}"
        );
    }
    Ok(())
}

/// #9940: a spread of an unread base or a variable-computed key on the root
/// config object may carry a snapshot override this walk never read, so the
/// reading stays at medium. A plain config, an array spread, a nested-object
/// spread and a literal computed key keep the credit.
#[test]
fn root_spread_of_unread_base_and_computed_key_refuse_but_plain_configs_keep_credit()
-> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    for (text, expected) in [
        (
            "module.exports = { testEnvironment: \"node\" };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { moduleFileExtensions: [...defaults.moduleFileExtensions, \"ts\"] };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { transform: { ...tsJestTransform }, testEnvironment: \"node\" };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { ...{ ...base } };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = async () => { const base = await load(); return { ...base, a: 1 }; };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = function () { return { ...base }; };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { re: /\\{/, ...base };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { a: /'/, ...base, b: /'/ };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { maxWorkers: cpus / 2, testEnvironment: \"node\" };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { [\"testEnvironment\"]: \"node\" };",
            OracleStrength::Strong,
        ),
        (
            "module.exports = { ...require(\"./jest.base\"), testEnvironment: \"node\" };",
            OracleStrength::Medium,
        ),
        (
            "const base = require(\"./jest.base\");\nmodule.exports = { ...base };",
            OracleStrength::Medium,
        ),
        (
            "export default defineConfig({ ...baseConfig, test: { globals: true } });",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { testEnvironment: \"node\", [name]: \"x\" };",
            OracleStrength::Medium,
        ),
        (
            "module.exports = { re: /'/, ...base };",
            OracleStrength::Medium,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-root-inheritance",
                PRICE_TEST,
                &[(SNAP_PATH, &jest), ("jest.config.js", text)]
            )?,
            vec![expected],
            "{text}"
        );
    }
    Ok(())
}

/// #9940 residuals must withhold speculative runner-config identity credit.
#[test]
fn exported_config_mutations_and_unread_merges_refuse() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    for (text, expected) in [
        (
            "const config = {}; config[name] = true; module.exports = config;",
            OracleStrength::Medium,
        ),
        (
            "const config = {}; config[name] ||= true; export default config;",
            OracleStrength::Medium,
        ),
        (
            "module.exports = mergeConfig(base, { testEnvironment: 'node' });",
            OracleStrength::Medium,
        ),
        (
            "export default defineConfig(mergeConfig(base, {}));",
            OracleStrength::Medium,
        ),
        (
            "const config = mergeConfig(base, {}); export default config;",
            OracleStrength::Medium,
        ),
        (
            "const config = {}; config. // earlier line\nprojects = ['./other']; module.exports = config;",
            OracleStrength::Medium,
        ),
        (
            "export default { testEnvironment: 'node' };",
            OracleStrength::Strong,
        ),
        (
            "const config = { testEnvironment: 'node' }; export default config;",
            OracleStrength::Strong,
        ),
        (
            "import { defineConfig as dc } from 'vite'; const config = {}; export default dc(config);",
            OracleStrength::Strong,
        ),
        (
            "const defineConfig = makeConfig; export default defineConfig({});",
            OracleStrength::Medium,
        ),
        (
            "module.exports = Object.assign({}, base, {});",
            OracleStrength::Medium,
        ),
        (
            "exports.default = mergeConfig(base, {});",
            OracleStrength::Medium,
        ),
        (
            "module.exports = {}; module.exports[name] = true;",
            OracleStrength::Medium,
        ),
        (
            "const config = { test: {} }; config.test[name] = true; export default config;",
            OracleStrength::Medium,
        ),
        (
            "const config = {}; config = mergeConfig(base, {}); export default config;",
            OracleStrength::Medium,
        ),
        (
            "const cpus = 4; const config = {maxWorkers: cpus / 2}; config. // splitkey\nprojects = ['./other']; module.exports = config;",
            OracleStrength::Medium,
        ),
        (
            "const cpus = 4; const config = {maxWorkers: cpus / 2}; module.exports = config;",
            OracleStrength::Strong,
        ),
        (
            "var config = {}, config = mergeConfig(base, {}); export default config;",
            OracleStrength::Medium,
        ),
        (
            "export const config = {}; export {config as default};",
            OracleStrength::Strong,
        ),
        ("module['exports'] = {};", OracleStrength::Strong),
        (
            "module[`exports`] = {}; module[`exports`][name] = true;",
            OracleStrength::Medium,
        ),
        (
            "const config = {}; config[`test`] = mergeConfig(base, {}); export default config;",
            OracleStrength::Medium,
        ),
        (
            "module['exports'] = {}; module['exports'][name] = true;",
            OracleStrength::Medium,
        ),
        (
            "exports.default = {}; exports.default[name] = true;",
            OracleStrength::Medium,
        ),
        (
            "const other = {}; other[name] = true; const config = {}; config.test = other; module.exports = config;",
            OracleStrength::Medium,
        ),
        (
            "const config = {}; config.test = {}; module.exports = config;",
            OracleStrength::Strong,
        ),
        (
            "module['exports'] = mergeConfig(base, {});",
            OracleStrength::Medium,
        ),
        (
            "const config = {}; Object.assign(config, base); module.exports = config;",
            OracleStrength::Medium,
        ),
        (
            "const config = {}; config.test = mergeConfig(base, {}); module.exports = config;",
            OracleStrength::Medium,
        ),
        (
            "export default { test: mergeConfig(base, {}) };",
            OracleStrength::Medium,
        ),
        (
            "export default { test: { ...base } };",
            OracleStrength::Medium,
        ),
        (
            "const config = mergeConfig(base, {}); export {config as default};",
            OracleStrength::Medium,
        ),
        (
            "const config = {}; export {config as default};",
            OracleStrength::Strong,
        ),
        ("export = mergeConfig(base, {});", OracleStrength::Medium),
        (
            "module.exports = {transform: {...data}, moduleFileExtensions: [...extensions]};",
            OracleStrength::Strong,
        ),
        (
            "const name = 'snapshot' + 'Resolver'; const config = {}; config[name] = './resolver.cjs'; module.exports = config;",
            OracleStrength::Medium,
        ),
        (
            r#"const config = {}; config["up\u0064ate"] = true; export default config;"#,
            OracleStrength::Medium,
        ),
        (
            "const config = {}; config[`testEnvironment`] = 'node'; export default config;",
            OracleStrength::Strong,
        ),
        (
            "const config = {}; config[1] = 'data'; export default config;",
            OracleStrength::Strong,
        ),
        (
            "const config = {}; void (config[name] === true); export default config;",
            OracleStrength::Strong,
        ),
        (
            "const data = {}; const other = {}; data['test'] = other; other[name] = true; export default {};",
            OracleStrength::Strong,
        ),
        (
            "const data = {}; data[name] = true; export default { transform: { ...data }, moduleFileExtensions: [...extensions] };",
            OracleStrength::Strong,
        ),
        (
            "export default { transform: mergeConfig(base, {}) };",
            OracleStrength::Strong,
        ),
        (
            "const config = {}; config['testEnvironment'] = 'node'; module.exports = config;",
            OracleStrength::Strong,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-config-residuals",
                PRICE_TEST,
                &[(SNAP_PATH, &jest), ("jest.config.js", text)]
            )?,
            vec![expected],
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn vitest_config_wrapper_alias_keeps_credit_but_dynamic_test_member_refuses() -> Result<(), String>
{
    let snapshot = jest_snap(&[("price 1", "140")]).replace(JEST_HEADER, VITEST_HEADER);
    for (text, expected) in [
        (
            "import {defineConfig as dc} from 'vitest/config'; export default dc({test: {}});",
            OracleStrength::Strong,
        ),
        (
            "const name = 'update'; const config = {test: {}}; config.test[name] = true; export default config;",
            OracleStrength::Medium,
        ),
        (
            "const config = {test: {}}; config['test'][name] = true; export default config;",
            OracleStrength::Medium,
        ),
        (
            "export default mergeConfig(base, {test: {}});",
            OracleStrength::Medium,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-vitest-config-admission",
                PRICE_TEST,
                &[(SNAP_PATH, &snapshot), ("vitest.config.ts", text)]
            )?,
            vec![expected],
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn block_commented_snapshot_entry_does_not_promote() -> Result<(), String> {
    let live = jest_snap(&[("price 1", "140")]);
    assert_eq!(
        strengths("snap-block-live", PRICE_TEST, &[(SNAP_PATH, &live)])?,
        vec![OracleStrength::Strong]
    );
    let commented = format!("{JEST_HEADER}/*\n{}*/\n", entry("price 1", "140"));
    assert_eq!(
        strengths("snap-block-comment", PRICE_TEST, &[(SNAP_PATH, &commented)])?,
        vec![OracleStrength::Medium]
    );
    Ok(())
}

#[test]
fn snapshot_entries_ignore_non_code_and_keep_live_counters() -> Result<(), String> {
    let live = entry("price 1", "140");
    let fake_one = entry("price 1", "fake");
    let fake_two = entry("price 2", "fake");
    let cases = [
        (
            format!("{JEST_HEADER}/*\n{fake_one}*/\n"),
            OracleStrength::Medium,
        ),
        (
            format!("{JEST_HEADER}const value = \"start\\\nexports[`price 1`] = fake\\\nend\";\n"),
            OracleStrength::Medium,
        ),
        (
            format!("{JEST_HEADER}{live}/*\n{fake_two}*/\n"),
            OracleStrength::Strong,
        ),
        (
            format!("{JEST_HEADER}exports[`other 1`] = `/* \\` \\${{x}} */`;\n{live}"),
            OracleStrength::Strong,
        ),
        (
            format!("{JEST_HEADER}{live}if (true) {{\n{fake_one}}}\n"),
            OracleStrength::Medium,
        ),
        (
            format!("{JEST_HEADER}{live}if (true) {{\n{fake_two}}}\n"),
            OracleStrength::Medium,
        ),
        (
            format!("{JEST_HEADER}{live}void (\n{fake_two});\n"),
            OracleStrength::Medium,
        ),
        (format!("{JEST_HEADER}{live}{live}"), OracleStrength::Medium),
        (
            format!("{JEST_HEADER}{live}{fake_two}"),
            OracleStrength::Medium,
        ),
        (
            format!("{JEST_HEADER}{live}/* unterminated"),
            OracleStrength::Medium,
        ),
    ];
    for (snap, expected) in cases {
        assert_eq!(
            strengths("snap-lexical", PRICE_TEST, &[(SNAP_PATH, &snap)])?,
            vec![expected],
            "{snap}"
        );
    }
    let hinted = "test(\"price\", () => { expect(price(150)).toMatchSnapshot(\"cap\"); });\n";
    let jest = jest_snap(&[("price: cap 1", "140")]);
    assert_eq!(
        strengths("snap-hint-live", hinted, &[(SNAP_PATH, &jest)])?,
        vec![OracleStrength::Strong]
    );
    let vitest = format!("{VITEST_HEADER}{live}");
    assert_eq!(
        strengths(
            "snap-vitest-live",
            PRICE_TEST,
            &[
                (SNAP_PATH, &vitest),
                ("vitest.config.ts", "export default { test: {} };")
            ]
        )?,
        vec![OracleStrength::Strong]
    );
    Ok(())
}

#[test]
fn adapter_snapshot_comment_does_not_expose_changed_owner() -> Result<(), String> {
    fn classify(label: &str, snap: &str) -> Result<ExposureClass, String> {
        let root = ts_unique_tempdir(label)?;
        ts_write_file(&root.join(".git/HEAD"), "x\n")?;
        ts_write_file(
            &root.join("src/price.ts"),
            "export function price(n: number): number {\n  return n + 1;\n}\n",
        )?;
        ts_write_file(&root.join("test/price.test.ts"), PRICE_TEST)?;
        ts_write_file(&root.join(SNAP_PATH), snap)?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[changed_with_lines(
                "src/price.ts",
                &[(2, "  return n + 1;")],
            )],
        );
        let _ = std::fs::remove_dir_all(&root);
        result?
            .findings
            .into_iter()
            .find(|finding| finding.probe.location.line == 2)
            .map(|finding| finding.class)
            .ok_or_else(|| format!("{label}: missing changed-owner finding"))
    }
    let live = jest_snap(&[("price 1", "140")]);
    let commented = format!("{JEST_HEADER}/*\n{}*/\n", entry("price 1", "140"));
    assert_eq!(
        classify("adapter-snap-live", &live)?,
        ExposureClass::Exposed
    );
    assert_eq!(
        classify("adapter-snap-comment", &commented)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn destructured_config_writes_refuse_but_unrelated_patterns_keep_credit() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    for (write, expected) in [
        ("[config] = [replacement];", OracleStrength::Medium),
        (
            "({config} = {config: replacement});",
            OracleStrength::Medium,
        ),
        (
            "({value: config} = {value: replacement});",
            OracleStrength::Medium,
        ),
        (
            "[config[name]] = ['./alternate.cjs'];",
            OracleStrength::Medium,
        ),
        (
            "({value: config[name]} = {value: './alternate.cjs'});",
            OracleStrength::Medium,
        ),
        (
            "[, {value: [config[name]]}] = input;",
            OracleStrength::Medium,
        ),
        ("[config = replacement] = input;", OracleStrength::Medium),
        ("({config = replacement} = input);", OracleStrength::Medium),
        ("[...config] = input;", OracleStrength::Medium),
        ("({...config} = input);", OracleStrength::Medium),
        ("[...config[name]] = input;", OracleStrength::Medium),
        ("({...config[name]} = input);", OracleStrength::Medium),
        ("[config.test] = [replacement];", OracleStrength::Medium),
        ("[config['test']] = [replacement];", OracleStrength::Medium),
        ("[config.test[name]] = [true];", OracleStrength::Medium),
        ("[config!] = [replacement];", OracleStrength::Medium),
        ("[config as any] = [replacement];", OracleStrength::Medium),
        (
            "[config satisfies unknown] = [replacement];",
            OracleStrength::Medium,
        ),
        ("[<any>config] = [replacement];", OracleStrength::Medium),
        (
            "[config[name]!] = ['./alternate.cjs'];",
            OracleStrength::Medium,
        ),
        (
            "for ([config] of [[replacement]]) {}",
            OracleStrength::Medium,
        ),
        (
            "for ([config[name]] of [['./alternate.cjs']]) {}",
            OracleStrength::Medium,
        ),
        (
            "for ({value: config[name]} of input) {}",
            OracleStrength::Medium,
        ),
        ("for (config in input) {}", OracleStrength::Medium),
        ("[other!] = [replacement];", OracleStrength::Strong),
        (
            "[config.testEnvironment!] = ['node'];",
            OracleStrength::Strong,
        ),
        ("for ([other] of input) {}", OracleStrength::Strong),
        ("for (other in config) {}", OracleStrength::Strong),
        ("[other] = [replacement];", OracleStrength::Strong),
        ("({config: other} = input);", OracleStrength::Strong),
        ("({other = config} = input);", OracleStrength::Strong),
        (
            "[, {value: [other[name]]}] = input;",
            OracleStrength::Strong,
        ),
        ("[...other] = input;", OracleStrength::Strong),
        ("({value: {...other}} = input);", OracleStrength::Strong),
        (
            "[config.testEnvironment] = ['node'];",
            OracleStrength::Strong,
        ),
        ("[config[1]] = ['data'];", OracleStrength::Strong),
        ("config.test = {};", OracleStrength::Strong),
    ] {
        let text = format!(
            "let config = {{test: {{}}}}; let other = {{}}; const name = 'snapshot' + 'Resolver'; const replacement = require('./base.cjs'); {write} module.exports = config;"
        );
        assert_eq!(
            strengths(
                "snap-config-patterns",
                PRICE_TEST,
                &[
                    (SNAP_PATH, &jest),
                    ("jest.config.ts", &text),
                    (
                        "base.cjs",
                        "module.exports = {snapshotResolver: './alternate.cjs'};"
                    )
                ]
            )?,
            vec![expected],
            "{write}"
        );
    }
    Ok(())
}

#[test]
fn wrapped_commonjs_exports_track_destructured_config_writes() -> Result<(), String> {
    let jest = jest_snap(&[("price 1", "140")]);
    for (body, expected) in [
        (
            "(module.exports as any) = replacement;",
            OracleStrength::Medium,
        ),
        ("module.exports! = replacement;", OracleStrength::Medium),
        (
            "(exports.default as any) = replacement;",
            OracleStrength::Medium,
        ),
        (
            "(module.exports as any) = config; [config[name]] = ['./alternate.cjs'];",
            OracleStrength::Medium,
        ),
        (
            "[config] = [replacement]; module.exports! = config;",
            OracleStrength::Medium,
        ),
        (
            "module.exports = config; [module.exports[name]] = ['./alternate.cjs'];",
            OracleStrength::Medium,
        ),
        (
            "[module.exports as any] = [replacement];",
            OracleStrength::Medium,
        ),
        (
            "({value: module.exports!} = {value: replacement});",
            OracleStrength::Medium,
        ),
        ("(module.exports as any) = {};", OracleStrength::Strong),
        ("module.exports! = {};", OracleStrength::Strong),
        (
            "(module['exports'] as any) = config;",
            OracleStrength::Strong,
        ),
        ("(exports.default as any) = config;", OracleStrength::Strong),
        (
            "(module.exports as any) = config; [other[name]] = ['data'];",
            OracleStrength::Strong,
        ),
    ] {
        let text = format!(
            "let config = {{}}; let other = {{}}; const name = 'snapshot' + 'Resolver'; const replacement = require('./base.cjs'); {body}"
        );
        assert_eq!(
            strengths(
                "snap-wrapped-exports",
                PRICE_TEST,
                &[
                    (SNAP_PATH, &jest),
                    ("jest.config.ts", &text),
                    (
                        "base.cjs",
                        "module.exports = {snapshotResolver: './alternate.cjs'};"
                    )
                ]
            )?,
            vec![expected],
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn snapshot_preset_must_be_known_on_the_exported_jest_config() -> Result<(), String> {
    let snap = jest_snap(&[("price 1", "140")]);
    for (file, text, expected) in [
        (
            "package.json",
            r#"{"\u006aest":{"preset":"custom-project"}}"#,
            OracleStrength::Medium,
        ),
        (
            "jest.config.cjs",
            "Object.assign(exports, {preset:'custom-project'});",
            OracleStrength::Medium,
        ),
        (
            "jest.config.cjs",
            "const c = {}; const a = c; Object.defineProperty(a, 'preset', {enumerable:true, value:'custom-project'}); module.exports = c;",
            OracleStrength::Medium,
        ),
        (
            "jest.config.cjs",
            "const c = {}; const a = {}; Object.assign(a, {preset:'custom-project'}); module.exports = c;",
            OracleStrength::Strong,
        ),
        (
            "jest.config.cjs",
            "exports.preset = 'custom-project';",
            OracleStrength::Medium,
        ),
        (
            "jest.config.cjs",
            "const c = {}; const a = c; const b = a; b.preset = 'custom-project'; module.exports = c;",
            OracleStrength::Medium,
        ),
        (
            "jest.config.cjs",
            "module.exports = {}; let a; a = module.exports; a['preset'] = 'custom-project';",
            OracleStrength::Medium,
        ),
        (
            "jest.config.cjs",
            "const c = {}; const a = c; const key = 'preset'; a[key] = 'custom-project'; module.exports = c;",
            OracleStrength::Medium,
        ),
        (
            "jest.config.cjs",
            "const c = {test:{}}; c.test.preset = 'custom-project'; module.exports = c;",
            OracleStrength::Strong,
        ),
        (
            "jest.config.cjs",
            "const c = {}; const a = {}; a.preset = 'custom-project'; module.exports = c;",
            OracleStrength::Strong,
        ),
        (
            "jest.config.cjs",
            "module.exports = {preset:'custom-project'};",
            OracleStrength::Medium,
        ),
        (
            "jest.config.js",
            "module.exports = {['preset']:'./private-preset.js'};",
            OracleStrength::Medium,
        ),
        (
            "unit-jest.config.ts",
            "const c = {preset: selectPreset()}; export default c;",
            OracleStrength::Medium,
        ),
        (
            "jest.config.cjs",
            "const c = {}; c.preset = './custom'; module.exports = c;",
            OracleStrength::Medium,
        ),
        (
            "jest.config.cjs",
            "const c = {}; c.preset += 'ts-jest'; module.exports = c;",
            OracleStrength::Medium,
        ),
        (
            "jest.config.json",
            r#"{"preset":"custom-project"}"#,
            OracleStrength::Medium,
        ),
        (
            "package.json",
            r#"{"jest":{"preset":"custom-project"}}"#,
            OracleStrength::Medium,
        ),
        (
            "jest.config.cjs",
            "module.exports = {preset:'ts-jest'};",
            OracleStrength::Strong,
        ),
        (
            "jest.config.cjs",
            "const c = {}; c.preset = 'ts-jest'; module.exports = c;",
            OracleStrength::Strong,
        ),
        (
            "jest.config.cjs",
            "module.exports = {transform: {preset:'custom-project'}};",
            OracleStrength::Strong,
        ),
        (
            "jest.config.cjs",
            "const unrelated = {preset:'custom-project'}; module.exports = {};",
            OracleStrength::Strong,
        ),
        (
            "jest.config.json",
            r#"{"preset":"ts-jest"}"#,
            OracleStrength::Strong,
        ),
        (
            "package.json",
            r#"{"jest":{"preset":"ts-jest"},"scripts":{"preset":"custom-project"}}"#,
            OracleStrength::Strong,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-root-preset",
                PRICE_TEST,
                &[(SNAP_PATH, &snap), (file, text)]
            )?,
            vec![expected],
            "{file}: {text}"
        );
    }
    // Vitest has no `preset` option. Its control needs a Vitest-written
    // snapshot: a Jest header under a Vitest config withholds credit anyway.
    let vitest = format!("{VITEST_HEADER}{}", entry("price 1", "140"));
    assert_eq!(
        strengths(
            "snap-root-preset",
            PRICE_TEST,
            &[
                (SNAP_PATH, &vitest),
                (
                    "vitest.config.ts",
                    "export default {preset:'custom-project'};"
                )
            ]
        )?,
        vec![OracleStrength::Strong]
    );
    Ok(())
}

#[test]
fn snapshot_preset_follows_exports_destructured_from_module() -> Result<(), String> {
    let snap = jest_snap(&[("price 1", "140")]);
    for (text, expected) in [
        // Destructuring `exports` out of `module` binds the exported object.
        (
            "module.exports = {}; const { exports: cfg } = module; cfg.preset = 'custom-project';",
            OracleStrength::Medium,
        ),
        (
            "const { exports: cfg = {} } = module; cfg.preset = 'custom-project';",
            OracleStrength::Medium,
        ),
        (
            "let cfg; ({ exports: cfg } = module); cfg['preset'] = 'custom-project';",
            OracleStrength::Medium,
        ),
        // Uses of `module` the reader does not follow decline credit.
        (
            "const { ...m } = module; m.exports.preset = 'custom-project';",
            OracleStrength::Medium,
        ),
        (
            "const m = module; m.exports.preset = 'custom-project';",
            OracleStrength::Medium,
        ),
        (
            "const key = 'exports'; const { [key]: cfg } = module; cfg.preset = 'custom-project';",
            OracleStrength::Medium,
        ),
        (
            "const holder = {}; ({ exports: holder.cfg } = module); holder.cfg.preset = 'custom-project';",
            OracleStrength::Medium,
        ),
        (
            "configure(module); module.exports = {};",
            OracleStrength::Medium,
        ),
        // Controls: a known preset, other options, other `module` fields,
        // `typeof module`, and nested option reads keep their credit.
        (
            "module.exports = {}; const { exports: cfg } = module; cfg.preset = 'ts-jest';",
            OracleStrength::Strong,
        ),
        (
            "module.exports = {}; const { exports: cfg } = module; cfg.testTimeout = 5000;",
            OracleStrength::Strong,
        ),
        (
            "const { id } = module; module.exports = {};",
            OracleStrength::Strong,
        ),
        (
            "if (typeof module !== 'undefined') { module.exports = {}; }",
            OracleStrength::Strong,
        ),
        (
            "module.exports = {globals: {}}; const { exports: { globals } } = module; globals.preset = 'custom-project';",
            OracleStrength::Strong,
        ),
    ] {
        let file = "jest.config.cjs";
        assert_eq!(
            strengths(
                "snap-root-preset",
                PRICE_TEST,
                &[(SNAP_PATH, &snap), (file, text)]
            )?,
            vec![expected],
            "{file}: {text}"
        );
    }
    Ok(())
}

#[test]
fn commonjs_jest_presets_follow_the_wrapper_receiver() -> Result<(), String> {
    use OracleStrength::{Medium, Strong};
    let snap = jest_snap(&[("price 1", "140")]);
    for (file, text, expected) in [
        ("jest.config.cjs", "this.preset = 'custom-project';", Medium),
        (
            "jest.config.cjs",
            "this['preset'] = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.js",
            "const c = this; c.preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "Object.assign(this, { preset: 'custom-project' });",
            Medium,
        ),
        (
            "jest.config.cjs",
            "(() => { this.preset = 'custom-project'; })();",
            Medium,
        ),
        (
            "jest.config.cjs",
            "const c = this; function f() { c.preset = 'custom-project'; } f();",
            Medium,
        ),
        ("jest.config.cjs", "this.preset = 'ts-jest';", Strong),
        ("jest.config.cjs", "function f() {}", Strong),
        (
            "jest.config.cjs",
            "function f() { this.preset = 'custom-project'; }",
            Strong,
        ),
        (
            "jest.config.cjs",
            "function f() { this.preset = 'custom-project'; } f.call(this);",
            Medium,
        ),
        (
            "jest.config.cjs",
            "function f() { return {preset: 'custom-project'}; } module.exports = f;",
            Medium,
        ),
        (
            "jest.config.cjs",
            "class C { static [this.preset = 'custom-project']() {} }",
            Medium,
        ),
        // Checked against Jest 29.7: the heritage clause, a destructuring
        // default and a later assignment run with the wrapper receiver; a
        // static field initializer runs with the class as receiver.
        (
            "jest.config.cjs",
            "class C extends (this.preset = 'custom-project', Object) {}",
            Medium,
        ),
        (
            "jest.config.cjs",
            "const {preset = (this.preset = 'custom-project')} = {};",
            Medium,
        ),
        (
            "jest.config.cjs",
            "var c; c = this; c.preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "eval(\"this.preset = 'custom-project'\");",
            Medium,
        ),
        (
            "jest.config.cjs",
            "eval(\"exports.preset = 'custom-project'\");",
            Medium,
        ),
        (
            "jest.config.cjs",
            "(eval)(\"this.preset = 'custom-project'\");",
            Medium,
        ),
        (
            "jest.config.cjs",
            "(0, eval)(\"this.preset = 'custom-project'\");",
            Strong,
        ),
        (
            "jest.config.cjs",
            "class C { static x = (this.preset = 'custom-project'); }",
            Strong,
        ),
        (
            "jest.config.cjs",
            "const x = { f() { this.preset = 'custom-project'; } };",
            Strong,
        ),
        (
            "jest.config.cjs",
            "class C { static { this.preset = 'custom-project'; } }",
            Strong,
        ),
        (
            "jest.config.cjs",
            "const x = { f() { const c = this; c.preset = 'custom-project'; } };",
            Strong,
        ),
        (
            "jest.config.cjs",
            "const x = { f() { Object.assign(this, {preset: 'custom-project'}); } };",
            Strong,
        ),
        (
            "jest.config.cjs",
            "this.globals = {}; this.globals.preset = 'custom-project';",
            Strong,
        ),
        (
            "jest.config.mjs",
            "configure(this); export default {};",
            Strong,
        ),
        (
            "jest.config.js",
            "configure(this); export default {};",
            Strong,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-wrapper-this",
                PRICE_TEST,
                &[(SNAP_PATH, &snap), (file, text)]
            )?,
            vec![expected],
            "{file}: {text}"
        );
    }
    Ok(())
}

#[test]
fn jest_preset_roots_reached_through_unfollowed_values_refuse() -> Result<(), String> {
    use OracleStrength::{Medium, Strong};
    // #19468. Checked against Jest 29.7 with a snapshot-moving preset: each
    // Medium row selects `custom-project`, and the committed snapshot passes
    // both the original and a changed `price`.
    let snap = jest_snap(&[("price 1", "140")]);
    for (file, text, expected) in [
        // The export leaves through a value position the reader does not follow.
        (
            "jest.config.cjs",
            "const f = () => exports; f().preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "[exports][0].preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "const f = () => this; f().preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "[this][0].preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "const f = () => module.exports; f().preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "const cfg = module.exports; const f = () => cfg; f().preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "const h = { c: exports }; h.c.preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "function f() { return exports; } f().preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "(0, exports).preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "(true ? exports : {}).preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "const h = {}; h.c = exports; h.c.preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "const [c] = [exports]; c.preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "new Holder(exports); module.exports = {};",
            Medium,
        ),
        (
            "jest.config.ts",
            "const config = {}; const f = () => config; f().preset = 'custom-project'; export default config;",
            Medium,
        ),
        // A destructuring default aliases the export.
        (
            "jest.config.cjs",
            "let other; ({ other = exports } = {}); other.preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "let other; [other = module.exports] = []; other.preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "const { other = exports } = {}; other['preset'] = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "((other = exports) => { other.preset = 'custom-project'; })();",
            Medium,
        ),
        // A preset written on a call result has no receiver to resolve.
        (
            "jest.config.cjs",
            "const cfg = module.exports; cfg.valueOf().preset = 'custom-project';",
            Medium,
        ),
        (
            "jest.config.cjs",
            "exports.valueOf()['preset'] = 'custom-project';",
            Medium,
        ),
        // An escaped export refuses whatever is written afterwards.
        (
            "jest.config.cjs",
            "const f = () => exports; f().preset = 'ts-jest';",
            Medium,
        ),
        // Controls: followed positions and known presets keep the credit.
        (
            "jest.config.ts",
            "const config = { testTimeout: 5000 }; (config as any).verbose = true; export default config;",
            Strong,
        ),
        (
            "jest.config.cjs",
            "exports.valueOf().preset = 'ts-jest';",
            Strong,
        ),
        (
            "jest.config.cjs",
            "const cfg = exports; cfg.testTimeout = 5000; if (typeof exports === 'object') { exports.verbose = true; }",
            Strong,
        ),
        (
            "jest.config.cjs",
            "const config = { testTimeout: 5000 }; config.verbose = true; module.exports = config;",
            Strong,
        ),
        (
            "jest.config.cjs",
            "const config = { testTimeout: 5000 }; module.exports = config; module.exports.default = config;",
            Strong,
        ),
        (
            "jest.config.cjs",
            "const config = { testTimeout: 5000 }; module.exports = config; module.exports.other = config;",
            Medium,
        ),
        (
            "jest.config.cjs",
            "let cfg; ({ exports: cfg } = module); cfg.testTimeout = 5000;",
            Strong,
        ),
        (
            "jest.config.cjs",
            "const { testTimeout } = exports; for (const key in exports) {}",
            Strong,
        ),
        (
            "jest.config.ts",
            "const config = { testTimeout: 5000 }; export default config;",
            Strong,
        ),
        (
            "jest.config.ts",
            "const config = { testTimeout: 5000 }; export { config as default };",
            Strong,
        ),
        (
            "jest.config.ts",
            "const config = { testTimeout: 5000 }; export = config;",
            Strong,
        ),
        (
            "jest.config.cjs",
            "let other; ({ other = exports } = {}); other.testTimeout = 5000;",
            Strong,
        ),
        (
            "jest.config.cjs",
            "const other = () => ({}); other().preset = 'ts-jest'; module.exports = {};",
            Strong,
        ),
        (
            "jest.config.cjs",
            "const x = { f() { return this; } }; x.f().testTimeout = 1; module.exports = {};",
            Strong,
        ),
    ] {
        assert_eq!(
            strengths(
                "snap-unfollowed-root",
                PRICE_TEST,
                &[(SNAP_PATH, &snap), (file, text)]
            )?,
            vec![expected],
            "{file}: {text}"
        );
    }
    Ok(())
}
