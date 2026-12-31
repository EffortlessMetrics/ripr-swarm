#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::plain_hover_summary;

#[test]
fn rewrites_producer_prose_but_not_user_source_text() {
    assert_eq!(
        plain_hover_summary("the equality-boundary check is missing"),
        "the equality-boundary check is missing"
    );
    // Known forms that append source text: the tail stays verbatim.
    assert_eq!(
        plain_hover_summary("Complete propagation witness reaches return value: discriminator"),
        "Complete propagation witness reaches return value: discriminator"
    );
    assert_eq!(
        plain_hover_summary("Related tests appear to reach f: discriminator_holds, discriminator"),
        "Related tests appear to reach f: discriminator_holds, discriminator"
    );
    // Backticked source text stays verbatim.
    assert_eq!(
        plain_hover_summary("no strong discriminator for `discriminator`"),
        "no strong check for `discriminator`"
    );
    // A lone backtick may belong to source text: leave the line alone.
    assert_eq!(
        plain_hover_summary("no strong discriminator for `x"),
        "no strong discriminator for `x"
    );
}

#[test]
fn says_spot_where_the_producer_says_seam() {
    assert_eq!(
        plain_hover_summary(
            "Related tests exercise the wrapper seam's converted callee (the changed owner is not invoked by them): seam_helper, seam"
        ),
        "Related tests exercise the wrapper spot's converted callee (the changed owner is not invoked by them): seam_helper, seam"
    );
    assert_eq!(
        plain_hover_summary(
            "TypeScript evidence is missing the SharedArrayBuffer discriminator for the configured Rust seam."
        ),
        "TypeScript evidence is missing the SharedArrayBuffer check for the configured Rust spot."
    );
}

#[test]
fn protects_bracketed_literals_and_name_token_tails() {
    assert_eq!(
        plain_hover_summary(
            "Tests have literals [\"discriminator\", 3], but no detected value matches changed boundary [4]; no strong discriminator"
        ),
        "Tests have literals [\"discriminator\", 3], but no detected value matches changed boundary [4]; no strong check"
    );
    assert_eq!(
        plain_hover_summary(
            "No test is seen calling f; tests share only its file or a name token: discriminator_ok, discriminator"
        ),
        "No test is seen calling f; tests share only its file or a name token: discriminator_ok, discriminator"
    );
}

#[test]
fn every_source_text_prefix_still_appears_in_a_producer() {
    // The prefix list is a reviewed allowlist; if a producer rewords its
    // summary the entry stops protecting anything, so fail loudly (#12284).
    // Production code only: test fixtures in the same files repeat the
    // wording and would mask a production reword.
    let producers = [
        include_str!("../../analysis/classify/flow.rs"),
        include_str!("../../analysis/classify/reach.rs"),
        include_str!("../../analysis/classify/infection.rs"),
        include_str!("../../../../ripr-contract/src/domain/classification.rs"),
    ]
    .map(|source| {
        // Cut at the real test module: producers carry earlier item-level
        // `#[cfg(test)]` attributes that a bare first-match cut would hit.
        source
            .split("#[cfg(test)]\nmod tests {")
            .next()
            .unwrap_or(source)
    })
    .join("\n");
    for prefix in super::SOURCE_TEXT_AFTER_COLON_PREFIXES {
        assert!(
            producers.contains(prefix),
            "no producer emits {prefix:?}; update SOURCE_TEXT_AFTER_COLON_PREFIXES"
        );
    }
}

#[test]
fn rewrites_producer_prose_after_a_label_colon() {
    // Real producer summaries (reveal.rs, Python static limit): the colon
    // separates a label from producer prose, which is rewritten.
    assert_eq!(
        plain_hover_summary(
            "Discriminator unconfirmed: no assertion text references this probe's changed expression"
        ),
        "Check unconfirmed: no assertion text references this probe's changed expression"
    );
    assert_eq!(
        plain_hover_summary(
            "Static limit `x`: cannot prove whether the generated cases include the changed discriminator."
        ),
        "Static limit `x`: cannot prove whether the generated cases include the changed check."
    );
    // A Rust path colon is not a label colon.
    assert_eq!(
        plain_hover_summary("std::cmp::max has no strong discriminator"),
        "std::cmp::max has no strong check"
    );
}

#[test]
fn leaves_source_text_from_an_unlisted_producer_verbatim() {
    // #12284: a producer off `SOURCE_TEXT_AFTER_COLON_PREFIXES` that appends
    // source text without backticks. Only words inside a known producer
    // phrase are rewritten, so the user's names survive.
    assert_eq!(
        plain_hover_summary("Some new producer form: discriminator, seams, Seam"),
        "Some new producer form: discriminator, seams, Seam"
    );
    // A hyphenated id is one token, not a phrase end.
    assert_eq!(
        plain_hover_summary("Receipt records improved movement for seam seam-happy."),
        "Receipt records improved movement for seam seam-happy."
    );
    assert_eq!(
        plain_hover_summary("value from wrapper seam's-cache"),
        "value from wrapper seam's-cache"
    );
    // A phrase word that is part of a longer word does not match.
    assert_eq!(
        plain_hover_summary("the configured Rust seams"),
        "the configured Rust seams"
    );
    // Source text next to a listed phrase keeps its own words.
    assert_eq!(
        plain_hover_summary("no strong discriminator; fields: discriminator"),
        "no strong check; fields: discriminator"
    );
}

#[test]
fn every_producer_vocabulary_phrase_is_safe_and_rewrites() {
    for phrase in super::PRODUCER_VOCABULARY_PHRASES {
        // A space keeps any single identifier, test name or path from
        // matching the phrase.
        assert!(phrase.contains(' '), "{phrase:?} has no space");
        let rewritten = plain_hover_summary(phrase);
        assert_ne!(rewritten, *phrase, "{phrase:?} rewrites nothing");
        assert!(
            crate::lsp::tests::jargon_words(&rewritten).is_empty(),
            "{phrase:?} keeps a vocabulary word: {rewritten:?}"
        );
    }
}

fn production_sources(dir: &std::path::Path, out: &mut String) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if path.is_dir() {
            if name != "tests" {
                production_sources(&path, out)?;
            }
        } else if name.ends_with(".rs")
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
            // The hover lists every phrase itself.
            && !path.ends_with("lsp/hover.rs")
        {
            let source = std::fs::read_to_string(&path)?;
            // Cut at the real test module, as the prefix rot test does.
            out.push_str(
                source
                    .split("#[cfg(test)]\nmod tests {")
                    .next()
                    .unwrap_or(&source),
            );
            out.push('\n');
        }
    }
    Ok(())
}

#[test]
fn every_producer_vocabulary_phrase_still_appears_in_a_producer() -> Result<(), String> {
    // The phrase list is a reviewed allowlist; an entry that neither a
    // producer nor a recorded report emits only hides a reword.
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut producers = String::new();
    production_sources(&src, &mut producers).map_err(|error| error.to_string())?;
    let (summaries, _) = fixture_stage_summaries()?;
    for phrase in super::PRODUCER_VOCABULARY_PHRASES {
        if !producers.contains(phrase) && !summaries.iter().any(|summary| summary.contains(phrase))
        {
            return Err(format!(
                "no producer or fixture report emits {phrase:?}; update PRODUCER_VOCABULARY_PHRASES"
            ));
        }
    }
    Ok(())
}

/// Producer prose of one stage summary as the hover shows it: backticked
/// spans, bracketed literal lists and the source-text tail of a listed prefix
/// form are the user's text and are dropped.
fn hover_prose(summary: &str) -> String {
    let mut prose = String::new();
    let mut in_code = false;
    let mut depth = 0usize;
    for c in summary.chars() {
        match c {
            '`' => in_code = !in_code,
            '[' if !in_code => depth += 1,
            ']' if !in_code => depth = depth.saturating_sub(1),
            _ if !in_code && depth == 0 => prose.push(c),
            _ => {}
        }
    }
    if super::SOURCE_TEXT_AFTER_COLON_PREFIXES
        .iter()
        .any(|prefix| summary.starts_with(prefix))
        && let Some((head, _)) = prose.split_once(": ")
    {
        return head.to_string();
    }
    prose
}

fn collect_stage_summaries(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(ripr) = map.get("ripr").and_then(serde_json::Value::as_object) {
                let reveal = ripr.get("reveal").and_then(serde_json::Value::as_object);
                for stage in ["reach", "infect", "propagate", "observe", "discriminate"] {
                    let stage = ripr
                        .get(stage)
                        .or_else(|| reveal.and_then(|reveal| reveal.get(stage)));
                    if let Some(summary) = stage
                        .and_then(|stage| stage.get("summary"))
                        .and_then(serde_json::Value::as_str)
                    {
                        out.push(summary.to_string());
                    }
                }
            }
            for child in map.values() {
                collect_stage_summaries(child, out);
            }
        }
        serde_json::Value::Array(items) => {
            for child in items {
                collect_stage_summaries(child, out);
            }
        }
        _ => {}
    }
}

fn fixture_json_files(
    dir: &std::path::Path,
    out: &mut Vec<std::path::PathBuf>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            fixture_json_files(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "json") {
            out.push(path);
        }
    }
    Ok(())
}

/// Distinct finding stage summaries recorded in fixture JSON, and the number
/// of JSON files read.
fn fixture_stage_summaries() -> Result<(Vec<String>, usize), String> {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut files = Vec::new();
    fixture_json_files(&fixtures, &mut files).map_err(|error| error.to_string())?;
    let mut summaries = Vec::new();
    for file in &files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        // Some fixture inputs are deliberately malformed JSON.
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        collect_stage_summaries(&value, &mut summaries);
    }
    summaries.sort();
    summaries.dedup();
    Ok((summaries, files.len()))
}

#[test]
fn every_fixture_stage_summary_vocabulary_word_is_rewritten() -> Result<(), String> {
    // Drift guard (#12284): the phrase list fails closed, so a new producer
    // phrase would quietly show "discriminator" or "seam" in the hover. Every
    // finding stage summary the fixture goldens record must come out of the
    // pass with no vocabulary word in its producer prose.
    let (summaries, files) = fixture_stage_summaries()?;
    let mut with_vocabulary = 0;
    let mut uncovered = Vec::new();
    for summary in &summaries {
        // An unbalanced backtick leaves the whole line verbatim by design.
        if summary.matches('`').count() % 2 == 1 {
            continue;
        }
        if crate::lsp::tests::jargon_words(&hover_prose(summary)).is_empty() {
            continue;
        }
        with_vocabulary += 1;
        let shown = plain_hover_summary(summary);
        if !crate::lsp::tests::jargon_words(&hover_prose(&shown)).is_empty() {
            uncovered.push(shown);
        }
    }
    if !uncovered.is_empty() {
        return Err(format!(
            "add the producer phrase to PRODUCER_VOCABULARY_PHRASES:\n{}",
            uncovered.join("\n")
        ));
    }
    // Zero subjects is not a pass: the goldens hold dozens of such summaries.
    if with_vocabulary < 50 {
        return Err(format!(
            "only {with_vocabulary} fixture stage summaries carry a vocabulary word in {} summaries from {files} files",
            summaries.len()
        ));
    }
    Ok(())
}

/// #20306: the rule number at the end of a summary is left out; a number in
/// the middle or in another form is text.
#[test]
fn leaves_out_the_spec_number_that_closes_a_summary() {
    assert_eq!(
        plain_hover_summary("TypeScript preview adapter: reach unknown (RIPR-SPEC-0027)."),
        "TypeScript preview adapter: reach unknown"
    );
    for kept in [
        "reach (RIPR-SPEC-0027) unknown",
        "reach unknown (RIPR-SPEC-next)",
        "reach unknown",
    ] {
        assert_eq!(plain_hover_summary(kept), kept);
    }
}
