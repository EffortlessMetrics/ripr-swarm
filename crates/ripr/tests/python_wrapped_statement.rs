//! #21522. Statement identity and finding counts on the public diff path.
#![cfg(feature = "lang-python")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::{ExposureClass, LanguageId};
use ripr::{CheckInput, CheckOutput, Mode, OutputFormat, render_check};
use std::{error::Error, fs};

type Check<T = ()> = Result<T, Box<dyn Error>>;

// A new block between the unchanged function header and its fallback.
// A space marks context and a minus marks a removed line.
fn check(block: &str, tests: &str) -> Check<CheckOutput> {
    let root = tempfile::tempdir()?;
    let header = "def choice(alpha, beta):";
    let import = if block.contains("imported(") {
        "from somewhere import imported\n"
    } else {
        ""
    };
    let mut source = format!("{import}{header}\n");
    let mut old = 2 + import.lines().count();
    for line in block.lines() {
        if !line.starts_with('+') {
            old += 1;
        }
        if !line.starts_with('-') {
            source.push_str(&line[1..]);
            source.push('\n');
        }
    }
    source.push_str("    return 0\n");
    fs::write(root.path().join("demo.py"), &source)?;
    if !tests.is_empty() {
        fs::write(root.path().join("test_demo.py"), tests)?;
    }
    let diff = root.path().join("change.diff");
    fs::write(
        &diff,
        format!(
            "diff --git a/demo.py b/demo.py\n--- a/demo.py\n+++ b/demo.py\n@@ -1,{old} +1,{} @@\n{} {header}\n{block}\n     return 0\n",
            source.lines().count(),
            if import.is_empty() {
                String::new()
            } else {
                format!(" {import}")
            }
        ),
    )?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    Ok(check_workspace_with_config(
        CheckInput {
            root: root.path().to_owned(),
            diff_file: Some(diff),
            mode: Mode::Draft,
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?)
}

fn added(source: &str) -> Check<CheckOutput> {
    check(
        &source
            .lines()
            .map(|s| format!("+{s}"))
            .collect::<Vec<_>>()
            .join("\n"),
        "",
    )
}

const CONDITION: &str = "    if (\n        alpha\n        and beta\n    ):\n        return 1";

#[test]
fn wrapped_condition_reports_the_whole_header_once() -> Check {
    let wrapped = added(CONDITION)?;
    let flat = added("    if (alpha and beta):\n        return 1")?;
    assert_eq!(flat.findings.len(), 2);
    assert_eq!(wrapped.findings.len(), 2);
    let first = &wrapped.findings[0];
    let direct = &flat.findings[0];
    assert_eq!(first.class, ExposureClass::NoStaticPath);
    assert_eq!(first.class, direct.class);
    assert_eq!(first.probe.family, direct.probe.family);
    assert_eq!(first.canonical_gap, direct.canonical_gap);
    assert_eq!(first.changed_sink, direct.changed_sink);
    assert_eq!(first.probe.location.line, 2);
    assert_eq!(wrapped.findings[1].probe.location.line, 6);
    assert_eq!(first.id, first.probe.id.0);
    assert_ne!(
        first.id,
        added(&CONDITION.replace("and beta", "or beta"))?.findings[0].id
    );
    let human = render_check(&wrapped, &OutputFormat::Human)?;
    assert!(human.contains("File: demo.py:2-5"), "{human}");
    assert!(
        human.contains("Changed behavior: if (") && human.contains("alpha and beta"),
        "{human}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&wrapped, &OutputFormat::Json)?)?;
    let counts = &json["analysis_outcome"]["outcome"]["counts"];
    assert_eq!(counts["probe_count"], 2);
    assert_eq!(counts["candidate_line_count"], 4);
    assert_eq!(counts["changed_line_count"], 5);
    assert_eq!(
        json["findings"].as_array().ok_or("missing findings")?.len(),
        2
    );
    assert_eq!(
        json["findings"][0]["probe"]["expression"],
        CONDITION
            .split_once("\n        return")
            .ok_or("missing body")?
            .0
    );
    assert_eq!(counts["finding_count"], 2);
    let hidden = added("    emit(alpha)\n    return (\n        'alpha'\n        'beta'\n    )")?;
    let digest = render_check(&hidden, &OutputFormat::Human)?;
    assert!(digest.contains("demo.py:3-6"), "{digest}");
    Ok(())
}

#[test]
fn adjacent_statements_keep_their_own_behavior_and_identity() -> Check {
    let statements = [
        "    table = {\n        'a': alpha,\n        'b': beta,\n    }",
        "    target = (\n        alpha\n        + beta\n    )",
        "    emit(\n        alpha,\n        beta,\n    )",
        "    emit(\n        alpha,\n        beta,\n    )",
        "    if (\n        any([\n            alpha,\n            beta\n        ])\n        and beta\n    ):",
        "        raise ValueError(\n            'bad',\n            alpha,\n        )",
        "    return (\n        'alpha'\n        'beta'\n    )",
    ];
    let report = added(&statements.join("\n"))?;
    let mut line = 2;
    let mut ids = std::collections::BTreeSet::new();
    assert_eq!(report.findings.len(), statements.len());
    for (finding, statement) in report.findings.iter().zip(statements) {
        assert_eq!(finding.class, ExposureClass::NoStaticPath);
        assert_eq!(finding.probe.expression, statement);
        assert_eq!(finding.probe.location.line, line);
        assert!(ids.insert(&finding.id));
        line += statement.lines().count();
    }
    Ok(())
}

#[test]
fn lexical_joins_keep_comments_and_string_contents_distinct() -> Check {
    let report = added(
        "    if (  # )\n        alpha == '#)'\n        # ]\n\n        and beta\n    ):\n        return 'alpha' \\\n            'beta'",
    )?;
    assert_eq!(report.findings.len(), 2);
    assert_eq!(report.findings[0].probe.location.line, 2);
    assert_eq!(report.findings[1].probe.location.line, 8);
    assert!(report.findings[0].probe.expression.contains("'#)'"));
    assert!(report.findings[1].probe.expression.contains("beta"));
    let preview = "if ( alpha == '#)' and beta ):";
    let sarif: serde_json::Value =
        serde_json::from_str(&render_check(&report, &OutputFormat::Sarif)?)?;
    let result = &sarif["runs"][0]["results"][0];
    let message = result["message"]["text"].as_str().ok_or("missing alert")?;
    assert!(message.contains(preview), "{message}");
    assert_eq!(
        result["properties"]["changed_expression"],
        report.findings[0].probe.expression
    );
    let missed = render_check(&report, &OutputFormat::MissedTxt)?;
    assert!(missed.contains(preview), "{missed}");
    let agent = render_check(&report, &OutputFormat::Agent)?;
    assert!(agent.contains(preview), "{agent}");
    Ok(())
}

#[test]
fn partial_edits_and_shared_lines_do_not_collapse() -> Check {
    let partial = check(
        "     if (\n-        beta\n-        and alpha\n+        alpha\n+        and beta\n     ):\n         return 1",
        "",
    )?;
    assert_eq!(
        partial
            .findings
            .iter()
            .map(|f| f.probe.location.line)
            .collect::<Vec<_>>(),
        [3, 4]
    );
    for block in [
        "    if (\n        alpha\n        and beta\n    ): return 1",
        "    emit(\n        alpha,\n        beta\n    ); emit(beta)",
    ] {
        let report = added(block)?;
        assert!(report.findings.len() > 1);
        assert!(
            report
                .findings
                .iter()
                .all(|f| !f.probe.expression.contains('\n'))
        );
    }
    let replacement = check(
        "-    emit(beta)\n+    emit(\n+        alpha,\n+        beta\n+    )",
        "",
    )?;
    assert!(replacement.findings.len() > 1);
    assert!(
        replacement
            .findings
            .iter()
            .all(|f| !f.probe.expression.contains('\n'))
    );
    let repeated = added("    emit(\n        alpha\n    ) + emit(\n        beta\n    )")?;
    assert_eq!(repeated.findings.len(), 1);
    assert!(repeated.findings[0].probe.expression.contains("beta"));
    Ok(())
}

#[test]
fn different_verdict_or_oracle_evidence_keeps_each_fragment() -> Check {
    // The opening return reaches the output boundary. Neither call
    // independently has that strength, even with no test link.
    let calls = added("    return (\n        emit(alpha)\n        + emit(beta)\n    )")?;
    assert_eq!(calls.findings.len(), 3);
    assert!(
        calls
            .findings
            .iter()
            .all(|row| row.class == ExposureClass::NoStaticPath)
    );
    assert_eq!(
        calls
            .findings
            .iter()
            .map(|row| row.ripr.propagate.state.as_str())
            .collect::<Vec<_>>(),
        ["yes", "weak", "weak"]
    );
    let limited = check(
        "+    return (\n+        alpha\n+        + imported(beta)\n+    )",
        "",
    )?;
    let observed = check(
        "+    return (\n+        alpha\n+        + beta\n+    )",
        "from demo import choice\ndef test_choice():\n    assert choice(1, 2) == 3\n",
    )?;
    assert_eq!(limited.findings.len(), 3);
    assert_eq!(limited.findings[0].class, ExposureClass::NoStaticPath);
    assert_eq!(limited.findings[2].class, ExposureClass::StaticUnknown);
    assert_eq!(observed.findings.len(), 3);
    assert!(
        observed
            .findings
            .iter()
            .all(|f| f.class == ExposureClass::Exposed)
    );
    assert_ne!(
        observed.findings[0].ripr.propagate.state,
        observed.findings[1].ripr.propagate.state
    );
    Ok(())
}
