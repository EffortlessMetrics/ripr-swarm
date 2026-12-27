//! Binds the nightly Windows Advisory fixture-producer pin to the two VS Code
//! suites it copies (#17203).
//!
//! `.github/workflows/windows-advisory.yml` runs two mocha suites and compares
//! the report with a hand-written list of full test titles. Twice a test was
//! added to a suite without the pin, and the nightly lane went red with no
//! test named. These tests read the pin and the suite sources and refuse when
//! they disagree, so the pull request that moves a title sees it.
//!
//! The suite sources are read as text. A title built by concatenation or a
//! template literal becomes a pattern with a wildcard for each computed part.
//! A title with no fixed text (a bare name, a double-quoted string, a call)
//! and any other call form (`test.only(`, `test.skip(`, `it(`, a nested or
//! double-quoted `suite(`) is refused instead of being skipped.
//!
//! Limits. A value added to or removed from a loop that builds titles is not
//! detected here: its titles match the same pattern, so that drift still
//! shows only in the nightly lane, which now names the titles. The pinned
//! counts are checked against the pinned titles, not against the suites, and
//! the passing/pending split is not derived from the suites' skip conditions.

const WORKFLOW: &str = include_str!("../../.github/workflows/windows-advisory.yml");
const SUITES: [(&str, &str); 2] = [
    (
        "fixture_producer",
        include_str!("../../editors/vscode/test/suite/fixture_producer.test.ts"),
    ),
    (
        "developer_setup",
        include_str!("../../editors/vscode/test/suite/developer_setup.test.ts"),
    ),
];
const STEP_NAME: &str = "Verify the native fixture producer denominator";

/// The pin the workflow step carries.
#[derive(Debug, PartialEq, Eq)]
struct Pin {
    passing: Vec<String>,
    pending: Vec<String>,
    counts: Vec<(String, usize)>,
}

/// One `test(...)` call in a suite source: literal parts of its full title,
/// with a wildcard between each pair and optionally at the end. The suite
/// name always leads, so the first part is a fixed prefix.
#[derive(Debug, PartialEq, Eq)]
struct TitlePattern {
    parts: Vec<String>,
    open_end: bool,
}

impl TitlePattern {
    fn is_literal(&self) -> bool {
        self.parts.len() == 1 && !self.open_end
    }

    fn display(&self) -> String {
        let mut text = self.parts.join("*");
        if self.open_end {
            text.push('*');
        }
        text
    }

    /// Each wildcard stands for at least one character.
    fn matches(&self, title: &str) -> bool {
        let Some((first, middle)) = self.parts.split_first() else {
            return false;
        };
        let Some(mut rest) = title.strip_prefix(first.as_str()) else {
            return false;
        };
        for (index, part) in middle.iter().enumerate() {
            let is_last = index + 1 == middle.len();
            let Some(after_wildcard) = rest.get(1..).filter(|_| rest.is_char_boundary(1)) else {
                return false;
            };
            if is_last && !self.open_end {
                return after_wildcard.ends_with(part.as_str());
            }
            let Some(found) = after_wildcard.find(part.as_str()) else {
                return false;
            };
            rest = after_wildcard.get(found + part.len()..).unwrap_or_default();
        }
        if self.open_end {
            !rest.is_empty()
        } else {
            rest.is_empty()
        }
    }
}

fn step_lines(workflow: &str) -> Vec<&str> {
    workflow
        .lines()
        .skip_while(|line| !line.contains(STEP_NAME))
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with("- name:"))
        .collect()
}

fn quoted_set(step: &[&str], opener: &str) -> Vec<String> {
    step.iter()
        .skip_while(|line| line.trim() != opener)
        .skip(1)
        .take_while(|line| line.trim() != "}")
        .filter_map(|line| {
            line.trim()
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix("\","))
                .map(str::to_string)
        })
        .collect()
}

fn pinned_counts(step: &[&str]) -> Vec<(String, usize)> {
    let Some(line) = step.iter().find(|line| line.contains("{'tests':")) else {
        return Vec::new();
    };
    let Some(start) = line.find("{'tests':") else {
        return Vec::new();
    };
    let Some(end) = line.get(start..).and_then(|rest| rest.find('}')) else {
        return Vec::new();
    };
    line.get(start + 1..start + end)
        .unwrap_or_default()
        .split(',')
        .filter_map(|pair| {
            let (key, value) = pair.split_once(':')?;
            let value = value.trim().parse::<usize>().ok()?;
            Some((key.trim().trim_matches('\'').to_string(), value))
        })
        .collect()
}

fn pin(workflow: &str) -> Pin {
    let step = step_lines(workflow);
    Pin {
        passing: quoted_set(&step, "expected = {"),
        pending: quoted_set(&step, "expected_pending = {"),
        counts: pinned_counts(&step),
    }
}

/// The text of the first argument of a `test(` call: everything up to the
/// callback.
fn title_argument(call: &str) -> Option<&str> {
    [", async ", ", function ", ", () =>"]
        .iter()
        .filter_map(|marker| call.find(marker))
        .min()
        .and_then(|end| call.get(..end))
}

fn title_pattern(suite: &str, argument: &str) -> Result<TitlePattern, String> {
    let mut parts: Vec<String> = Vec::new();
    let mut pending_wildcard = false;
    let push =
        |literal: &str, parts: &mut Vec<String>, wildcard_before: bool| match parts.last_mut() {
            Some(last) if !wildcard_before => last.push_str(literal),
            _ => parts.push(literal.to_string()),
        };
    parts.push(format!("{suite} "));
    if let Some(body) = argument
        .strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
    {
        let mut rest = body;
        while let Some(start) = rest.find("${") {
            let (literal, tail) = rest.split_at(start);
            if !literal.is_empty() {
                push(literal, &mut parts, pending_wildcard);
            }
            let Some(close) = tail.find('}') else {
                return Err(format!("unclosed template part in {argument}"));
            };
            pending_wildcard = true;
            rest = tail.get(close + 1..).unwrap_or_default();
        }
        if !rest.is_empty() {
            push(rest, &mut parts, pending_wildcard);
            pending_wildcard = false;
        }
    } else {
        for piece in argument.split(" + ") {
            let piece = piece.trim();
            let literal = piece
                .strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''));
            match literal {
                Some(text) if text.contains('\'') => {
                    return Err(format!("title piece has an inner quote: {argument}"));
                }
                Some(text) => {
                    push(text, &mut parts, pending_wildcard);
                    pending_wildcard = false;
                }
                None if piece.is_empty()
                    || piece.contains('\'')
                    || piece.contains('`')
                    || piece.contains('"') =>
                {
                    return Err(format!("title is not readable as text: {argument}"));
                }
                None => pending_wildcard = true,
            }
        }
    }
    // A title with no fixed text of its own (a bare name, or a template that
    // is one computed part) would match every pinned title of its suite and
    // hide an added or removed test.
    if parts.len() == 1 && parts.first().map(String::len) == Some(suite.len() + 1) {
        return Err(format!("title has no fixed text to compare: {argument}"));
    }
    Ok(TitlePattern {
        parts,
        open_end: pending_wildcard,
    })
}

/// Call forms this reader does not follow. A suite that starts using one is
/// refused, so its tests are not skipped without a word.
const UNREAD_CALLS: [&str; 7] = [
    "suite(",
    "suite.",
    "test.",
    "it(",
    "it.",
    "describe(",
    "describe.",
];

fn suite_patterns(source: &str) -> Result<Vec<TitlePattern>, String> {
    let mut suite: Option<String> = None;
    let mut patterns = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = line.strip_prefix("suite('") {
            let Some(end) = rest.find('\'') else {
                return Err(format!("suite name is not readable: {line}"));
            };
            suite = rest.get(..end).map(str::to_string);
        } else if let Some(call) = trimmed.strip_prefix("test(") {
            let Some(suite) = suite.as_deref() else {
                return Err(format!("test before any suite: {line}"));
            };
            let Some(argument) = title_argument(call) else {
                return Err(format!("test title is not readable: {line}"));
            };
            patterns.push(title_pattern(suite, argument)?);
        } else if UNREAD_CALLS.iter().any(|form| trimmed.starts_with(form)) {
            return Err(format!("suite or test call form is not read: {line}"));
        }
    }
    Ok(patterns)
}

/// Every disagreement between the pin and the suite sources, in plain words.
fn disagreements(pin: &Pin, patterns: &[TitlePattern]) -> Vec<String> {
    let mut found = Vec::new();
    let pinned: Vec<&String> = pin.passing.iter().chain(pin.pending.iter()).collect();
    for title in &pin.passing {
        if pin.pending.contains(title) {
            found.push(format!("pinned as both passing and pending: {title}"));
        }
    }
    for pattern in patterns {
        if !pinned.iter().any(|title| pattern.matches(title)) {
            found.push(format!(
                "suite test is not in the workflow pin: {}",
                pattern.display()
            ));
        }
    }
    for title in &pinned {
        if !patterns.iter().any(|pattern| pattern.matches(title)) {
            found.push(format!("pinned title is not a suite test: {title}"));
        }
    }
    let expected_counts = [
        ("tests", pinned.len()),
        ("passes", pin.passing.len()),
        ("failures", 0),
        ("pending", pin.pending.len()),
    ];
    for (key, value) in expected_counts {
        let pinned_value = pin
            .counts
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, count)| *count);
        if pinned_value != Some(value) {
            found.push(format!(
                "pinned count '{key}' is {pinned_value:?}, the pinned titles give {value}"
            ));
        }
    }
    found
}

fn all_patterns() -> Result<Vec<TitlePattern>, String> {
    let mut patterns = Vec::new();
    for (_, source) in SUITES {
        patterns.extend(suite_patterns(source)?);
    }
    Ok(patterns)
}

#[test]
fn the_workflow_pin_matches_the_two_suites_it_copies() -> Result<(), String> {
    let pin = pin(WORKFLOW);
    let patterns = all_patterns()?;
    // The parsed subjects must be the real ones before any comparison counts.
    assert!(
        pin.passing.len() >= 30 && pin.pending.len() >= 8,
        "the workflow pin was not read: {} passing, {} pending",
        pin.passing.len(),
        pin.pending.len()
    );
    assert!(
        patterns.len() >= 30,
        "the suite sources were not read: {} tests",
        patterns.len()
    );
    assert!(
        patterns.iter().any(|pattern| !pattern.is_literal()),
        "the suites build some titles from loop values; none was read as a pattern"
    );
    for (name, _) in SUITES {
        assert!(
            WORKFLOW.contains(&format!("out/test/suite/{name}.test.js")),
            "the workflow no longer runs the {name} suite this test reads"
        );
    }
    let found = disagreements(&pin, &patterns);
    assert!(
        found.is_empty(),
        "the fixture-producer pin in .github/workflows/windows-advisory.yml \
         (step '{STEP_NAME}') and the VS Code suites disagree. Update the pinned \
         titles and counts in that step:\n{}",
        found.join("\n")
    );
    Ok(())
}

#[test]
fn an_added_renamed_or_removed_test_is_named() -> Result<(), String> {
    let pin = pin(WORKFLOW);
    let mut patterns = all_patterns()?;

    // A test added to a suite without the pin (#17023, #15915).
    patterns.push(title_pattern(
        "Developer setup capability boundary",
        "'a new control nobody pinned'",
    )?);
    let found = disagreements(&pin, &patterns);
    assert!(
        found.contains(
            &"suite test is not in the workflow pin: Developer setup capability boundary a new control nobody pinned"
                .to_string()
        ),
        "an added test must be named: {found:?}"
    );
    patterns.pop();

    // A test removed from a suite while the pin keeps its title.
    let removed = patterns.remove(0);
    let found = disagreements(&pin, &patterns);
    assert!(
        found
            .iter()
            .any(|line| line == &format!("pinned title is not a suite test: {}", removed.display())),
        "a removed test must be named: {found:?}"
    );
    patterns.insert(0, removed);

    // A count that no longer follows from the pinned titles.
    let mut stale = Pin {
        passing: pin.passing.clone(),
        pending: pin.pending.clone(),
        counts: pin.counts.clone(),
    };
    for (key, value) in &mut stale.counts {
        if key == "passes" {
            *value += 1;
        }
    }
    let found = disagreements(&stale, &patterns);
    assert!(
        found
            .iter()
            .any(|line| line.contains("pinned count 'passes'")),
        "a stale count must be named: {found:?}"
    );
    Ok(())
}

#[test]
fn computed_title_parts_become_wildcards() -> Result<(), String> {
    let suite = "Genuine fixture producer process boundary";
    let template = title_pattern(suite, "`${mode} terminates an owned descendant`")?;
    assert!(!template.is_literal());
    assert!(template.matches(
        "Genuine fixture producer process boundary cancel-active-tree terminates an owned descendant"
    ));
    assert!(!template.matches(
        "Genuine fixture producer process boundary  terminates an owned descendant and more"
    ));
    let joined = title_pattern("S", "'refuses ' + kind + ' host evidence'")?;
    assert!(joined.matches("S refuses absent host evidence"));
    assert!(!joined.matches("S refuses host evidence"));
    assert!(!joined.matches("S accepts absent host evidence"));
    let tail = title_pattern("S", "'clears prior success before ' + phase")?;
    assert!(tail.matches("S clears prior success before report refusal"));
    assert!(!tail.matches("S clears prior success before "));
    let fixed = title_pattern("S", "'retains the final transcript'")?;
    assert!(fixed.is_literal());
    assert!(fixed.matches("S retains the final transcript"));
    assert!(!fixed.matches("S retains the final transcript twice"));
    let Err(reason) = title_pattern("S", "titleFor('x')") else {
        return Err("a title built by a call must be refused".to_string());
    };
    assert!(reason.contains("not readable as text"), "{reason}");
    Ok(())
}

#[test]
fn a_title_or_call_form_that_cannot_be_compared_is_refused() -> Result<(), String> {
    // Each of these would otherwise match every pinned title of its suite, or
    // not be read at all, and hide an added or removed test.
    for argument in ["someTitle", "`${name}`", "\"a double-quoted title\""] {
        let Err(reason) = title_pattern("S", argument) else {
            return Err(format!("{argument} must be refused"));
        };
        assert!(
            reason.contains("no fixed text") || reason.contains("not readable as text"),
            "{reason}"
        );
    }
    for call in [
        "test.only('a', async () => {});",
        "test.skip('a', async () => {});",
        "it('a', async () => {});",
        "    suite('nested', () => {",
        "suite(\"double\", () => {",
    ] {
        let source = format!("suite('S', () => {{\n{call}\n");
        let Err(reason) = suite_patterns(&source) else {
            return Err(format!("{call} must be refused"));
        };
        assert!(reason.contains("is not read"), "{reason}");
    }
    let read = suite_patterns("suite('S', () => {\n    test('a', async () => {});\n")?;
    assert_eq!(read.len(), 1);
    Ok(())
}

#[test]
fn the_step_names_the_titles_that_moved() {
    let step = step_lines(WORKFLOW).join("\n");
    for needle in [
        "pinned but not passing: {missing}",
        "passing but not pinned: {unexpected}",
        "not pending: {missing}; newly pending: {unexpected}",
        "unexpected Windows denominator: observed {observed_stats}",
    ] {
        assert!(
            step.contains(needle),
            "the denominator step must say what moved ({needle})"
        );
    }
}
