//! Fail-closed reading of Kani's ordinary property summary (`** N of M failed`).
//!
//! A success verdict whose summary disagrees with it is not evidence of a
//! successful proof. The summary stays optional so compact legacy inputs keep
//! their meaning; when it is present it must be single, well formed and
//! consistent with the verdict.

#[derive(Debug, Default, PartialEq, Eq)]
struct OrdinarySummary {
    failed: u64,
    total: u64,
    undetermined: u64,
    unreachable: u64,
}

fn decimal_count(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_ordinary_summary(line: &str) -> Option<OrdinarySummary> {
    let (counts, suffix) = line.trim().strip_prefix("** ")?.split_once(" failed")?;
    let mut words = counts.split_whitespace();
    let failed = decimal_count(words.next()?)?;
    if words.next()? != "of" {
        return None;
    }
    let total = decimal_count(words.next()?)?;
    if words.next().is_some() || failed > total {
        return None;
    }
    let mut summary = OrdinarySummary {
        failed,
        total,
        ..Default::default()
    };
    if !suffix.is_empty() {
        let details = suffix.strip_prefix(" (")?.strip_suffix(')')?;
        for detail in details.split(',') {
            if let Some(count) = detail.strip_suffix(" undetermined") {
                if summary.undetermined != 0 || summary.unreachable != 0 {
                    return None;
                }
                summary.undetermined = decimal_count(count)?;
                if summary.undetermined == 0 {
                    return None;
                }
            } else {
                let count = detail.strip_suffix(" unreachable")?;
                if summary.unreachable != 0 {
                    return None;
                }
                summary.unreachable = decimal_count(count)?;
                if summary.unreachable == 0 {
                    return None;
                }
            }
        }
    }
    if summary
        .failed
        .checked_add(summary.undetermined)?
        .checked_add(summary.unreachable)?
        > total
    {
        return None;
    }
    Some(summary)
}

/// Checks the ordinary summary of one harness block against a success verdict.
///
/// `expected_panic` is true for Kani's `should_panic` success verdict, where
/// at least one failed property is the expected outcome. Quoted property
/// descriptions are native payload and are never read as a summary.
pub(super) fn validate_ordinary_summary(output: &str, expected_panic: bool) -> Result<(), String> {
    let mut summaries = Vec::new();
    let mut description_open = false;
    for raw in output.lines() {
        let line = raw.trim();
        if description_open {
            description_open = !line.ends_with('"');
            continue;
        }
        if let Some(description) = line.strip_prefix("- Description:") {
            let description = description.trim();
            if !description.starts_with('"') {
                return Err(
                    "ordinary property summary follows malformed description metadata".to_string(),
                );
            }
            description_open = description.len() == 1 || !description.ends_with('"');
            continue;
        }
        if line.starts_with("** ") && !line.contains(" cover properties satisfied") {
            summaries.push(line);
        }
    }
    if description_open {
        return Err(
            "ordinary property summary follows unterminated description metadata".to_string(),
        );
    }
    let summary = match summaries.as_slice() {
        [] => return Ok(()),
        [line] => parse_ordinary_summary(line)
            .ok_or("ordinary property summary is malformed or inconsistent")?,
        _ => return Err("multiple ordinary property summaries for one harness".to_string()),
    };
    if summary.undetermined != 0 || (summary.failed != 0) != expected_panic {
        return Err("ordinary property summary contradicts successful verification".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{HarnessStatus, classify_output};

    const PANIC_SUCCESS: &str =
        "VERIFICATION:- SUCCESSFUL (encountered one or more panics as expected)";

    fn block(summary: &str, verdict: &str) -> String {
        format!(
            "RESULTS:\nCheck 1: m::proof.assertion.1\n\t - Status: SUCCESS\n\t - Description: \"assertion\"\nSUMMARY:\n{summary}\n ** 1 of 1 cover properties satisfied\n{verdict}\n"
        )
    }

    #[test]
    fn consistent_or_absent_ordinary_summary_keeps_the_verdict() {
        for summary in [
            " ** 0 of 1 failed",
            " ** 0 of 3 failed (1 unreachable)",
            " ** 0 of 0 failed",
            "",
        ] {
            let output = block(summary, "VERIFICATION:- SUCCESSFUL");
            assert_eq!(
                classify_output(&output),
                HarnessStatus::Verified,
                "{summary}"
            );
        }
        let expected_panic = block(" ** 1 of 2 failed", PANIC_SUCCESS);
        assert_eq!(classify_output(&expected_panic), HarnessStatus::Verified);
    }

    #[test]
    fn contradictory_duplicate_or_malformed_ordinary_summary_is_not_established() {
        for summary in [
            " ** 1 of 1 failed",
            " ** 2 of 1 failed",
            " ** 0 of 1 failed\n ** 0 of 1 failed",
            " ** 0 of 1 failed\n ** 1 of 1 failed",
            " ** +0 of 1 failed",
            " ** -1 of 1 failed",
            " ** 0 / 1 failed",
            " ** invalid of 1 failed",
            " ** 0 of invalid failed",
            " ** 0 of 18446744073709551616 failed",
            " ** 0 of 1 failed unexpectedly",
            " ** 0 of 1 failed (0 unreachable)",
            " ** 0 of 1 failed (1 undetermined)",
            " ** 0 of 2 failed (1 unreachable,1 undetermined)",
            " ** 0 of 2 failed (1 unreachable,1 unreachable)",
            " ** 0 of 1 failed (1 unreachable,1 unreachable)",
            " ** 0 of 18446744073709551615 failed (18446744073709551615 undetermined,1 unreachable)",
            " ** 0 of 1 failed (unknown)",
            " ** 0 of 1 failed (0 undetermined)",
            " ** 0 of 1 extra failed",
            " ** 0 of 1 passed",
        ] {
            let output = block(summary, "VERIFICATION:- SUCCESSFUL");
            let result = classify_output(&output);
            assert!(
                matches!(&result, HarnessStatus::NotEstablished(detail) if detail.contains("ordinary property")),
                "{summary}: {result:?}"
            );
        }
    }

    #[test]
    fn expected_panic_verdict_needs_a_failed_property_and_plain_success_none() {
        let no_failure = classify_output(&block(" ** 0 of 1 failed", PANIC_SUCCESS));
        assert!(
            matches!(&no_failure, HarnessStatus::NotEstablished(detail) if detail.contains("contradicts")),
            "{no_failure:?}"
        );
        let failure = classify_output(&block(" ** 1 of 1 failed", "VERIFICATION:- SUCCESSFUL"));
        assert!(
            matches!(&failure, HarnessStatus::NotEstablished(detail) if detail.contains("contradicts")),
            "{failure:?}"
        );
    }

    #[test]
    fn counts_beyond_the_total_and_unknown_success_text_are_not_established() {
        // One failed plus one unreachable cannot fit in a total of one.
        let overfull = classify_output(&block(" ** 1 of 1 failed (1 unreachable)", PANIC_SUCCESS));
        assert!(
            matches!(&overfull, HarnessStatus::NotEstablished(detail) if detail.contains("malformed")),
            "{overfull:?}"
        );
        let fits = classify_output(&block(" ** 1 of 2 failed (1 unreachable)", PANIC_SUCCESS));
        assert_eq!(fits, HarnessStatus::Verified);
        let unknown = classify_output(&block(
            " ** 1 of 1 failed",
            "VERIFICATION:- SUCCESSFUL (with reservations)",
        ));
        assert!(
            matches!(&unknown, HarnessStatus::NotEstablished(detail) if detail.contains("unrecognized success verdict")),
            "{unknown:?}"
        );
    }

    #[test]
    fn text_that_only_starts_with_stars_is_not_a_summary() {
        let output = "Failed Checks: note\n**not a summary line\n ** 0 of 1 failed\n ** 1 of 1 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n";
        assert_eq!(classify_output(output), HarnessStatus::Verified);
    }

    #[test]
    fn quoted_descriptions_are_not_read_as_summaries() {
        let quoted = "Check 1: m::proof.assertion.1\n\t - Status: SUCCESS\n\t - Description: \"first line\n ** 1 of 1 failed\nlast line\"\n ** 0 of 1 failed\n ** 1 of 1 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n";
        assert_eq!(classify_output(quoted), HarnessStatus::Verified);
        for broken in [
            "\t - Description: bare\n ** 1 of 1 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n",
            "\t - Description: \"open\n ** 1 of 1 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n",
        ] {
            let result = classify_output(broken);
            assert!(
                matches!(&result, HarnessStatus::NotEstablished(detail) if detail.contains("description metadata")),
                "{broken}: {result:?}"
            );
        }
    }

    #[test]
    fn more_than_one_verdict_line_is_not_established() {
        for output in [
            " ** 1 of 1 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\nVERIFICATION:- SUCCESSFUL\n",
            " ** 1 of 1 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\nVERIFICATION:- FAILED\n",
            "VERIFICATION:- FAILED\nVERIFICATION:- FAILED\n",
        ] {
            let result = classify_output(output);
            assert!(
                matches!(&result, HarnessStatus::NotEstablished(detail) if detail.contains("more than one")),
                "{output}: {result:?}"
            );
        }
    }
}
