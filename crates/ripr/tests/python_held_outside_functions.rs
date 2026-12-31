//! A function that only a class body, a decorator or a table holds may run
//! through it: the finding names that instead of asking for a new test
//! (#23358; RIPR-SPEC-0028).
#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const RATE: &str = "def rate(n):\n    if n >= 5:\n        return 1\n    return 0\n";
const HELD: &str = "No statically reachable Python test path was found; a test may reach a class, decorated function or table that holds this owner as a value";

struct Reading {
    class: String,
    limit: String,
    related: usize,
    missing: String,
    evidence: String,
}

/// The finding for the boundary in `rate`, which `app/rates.py` defines above
/// `beside`. `app/use.py` holds `user` and `tests/test_use.py` holds `test`.
fn check(beside: &str, user: &str, test: &str) -> Result<Reading, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-held-outside-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    for (name, text) in [
        (
            "pyproject.toml",
            "[project]\nname = 'app'\nversion = '0'\n".to_string(),
        ),
        ("app/__init__.py", String::new()),
        ("app/rates.py", format!("{RATE}{beside}")),
        ("app/use.py", user.to_string()),
        ("tests/test_use.py", test.to_string()),
        (
            "change.diff",
            "--- a/app/rates.py\n+++ b/app/rates.py\n@@ -2 +2 @@\n-    if n > 5:\n+    if n >= 5:\n"
                .to_string(),
        ),
    ] {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, text).map_err(|error| error.to_string())?;
    }
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let text = render_check(&report, &OutputFormat::Json)?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let finding = &json["findings"][0];
    Ok(Reading {
        class: finding["classification"]
            .as_str()
            .ok_or_else(|| format!("no class in {text}"))?
            .to_string(),
        limit: finding["static_limit_kind"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        related: finding["related_tests"].as_array().map_or(0, Vec::len),
        missing: finding["missing"].to_string(),
        evidence: finding["evidence"].to_string(),
    })
}

fn test_of(name: &str, call: &str) -> String {
    format!("from app.use import {name}\n\n\ndef test_use():\n    assert {call} == 1\n")
}

const HOLDERS: &[(&str, &str, &str, &str)] = &[
    (
        "class field",
        "from typing import NamedTuple\n\n\nclass Policy(NamedTuple):\n    on: object = rate\n",
        "Policy",
        "Policy().on(5)",
    ),
    (
        "class attribute",
        "class Policy:\n    on = rate\n",
        "Policy",
        "Policy.on(5)",
    ),
    (
        "table in a class",
        "class Policy:\n    ons = {'r': rate}\n",
        "Policy",
        "Policy().ons['r'](5)",
    ),
    (
        "static method",
        "class Policy:\n    rate = staticmethod(rate)\n",
        "Policy",
        "Policy.rate(5)",
    ),
    (
        "annotation",
        "from typing import Annotated\nfrom pydantic import AfterValidator, BaseModel\n\n\nclass Policy(BaseModel):\n    on: Annotated[int, AfterValidator(rate)]\n",
        "Policy",
        "Policy(on=5).on",
    ),
    (
        "annotation by its name",
        "from typing import Annotated\nfrom pydantic import AfterValidator, BaseModel\n\nInt = Annotated[int, AfterValidator(rate)]\n\n\nclass Policy(BaseModel):\n    on: Int | None\n",
        "Policy",
        "Policy(on=5).on",
    ),
    (
        "field argument",
        "from django.db import models\n\n\nclass Policy(models.Model):\n    on = models.IntegerField(validators=[rate])\n",
        "Policy",
        "Policy(5).on",
    ),
    (
        "decorator argument",
        "from lib import wraps_with\n\n\n@wraps_with(rate)\ndef outer(n):\n    return n\n",
        "outer",
        "outer(5)",
    ),
    ("table", "table = [rate]\n", "table", "table[0](5)"),
    (
        "class behind a function",
        "class Policy:\n    on = rate\n\n\ndef outer(n):\n    return Policy().on(n)\n",
        "outer",
        "outer(5)",
    ),
];

#[test]
fn a_test_that_uses_the_holder_names_the_limit() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (case, holder, name, call) in HOLDERS {
        let test = test_of(name, call);
        for (place, reading) in [
            (
                "another module",
                check(
                    "",
                    &format!("from app.rates import rate\n\n{holder}"),
                    &test,
                )?,
            ),
            (
                "same module",
                check(
                    &format!("\n\n{holder}"),
                    "",
                    &test.replace("app.use", "app.rates"),
                )?,
            ),
        ] {
            if reading.class != "no_static_path"
                || reading.limit != "python_transitive_reach_unresolved"
                || reading.related != 0
                || !reading.missing.contains(HELD)
                || !reading.evidence.contains("test_use")
            {
                wrong.push((
                    case,
                    place,
                    reading.class,
                    reading.limit,
                    reading.related,
                    reading.missing,
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

#[test]
fn a_function_that_hands_it_over_says_so_in_the_missing_line() -> Result<(), String> {
    let reading = check(
        "",
        "from app.rates import rate\n\n\ndef outer(n, on=rate):\n    return on(n)\n",
        &test_of("outer", "outer(5)"),
    )?;
    assert_eq!(reading.limit, "python_transitive_reach_unresolved");
    assert!(
        reading
            .missing
            .contains("a test may reach a function that holds this owner as a value"),
        "{}",
        reading.missing
    );
    Ok(())
}

#[test]
fn a_holder_no_test_uses_changes_nothing() -> Result<(), String> {
    let policy = "class Policy:\n    on = rate\n";
    let imported = format!("from app.rates import rate\n\n\n{policy}");
    let mut wrong = Vec::new();
    for (case, user, test) in [
        (
            "no test names the class",
            imported.clone(),
            "def test_use():\n    assert 1 == 1\n".to_string(),
        ),
        (
            "class of the same name from elsewhere",
            imported.clone(),
            test_of("Policy", "Policy.on(5)").replace("app.use", "other"),
        ),
        (
            "named in a comment only",
            imported,
            "from app.use import Policy\n\n\ndef test_use():\n    # Policy\n    assert 1 == 1\n"
                .to_string(),
        ),
        (
            "another function of that name",
            format!("from other import rate\n\n\n{policy}"),
            test_of("Policy", "Policy.on(5)"),
        ),
        (
            "name bound again",
            format!("from app.rates import rate\n\nrate = len\n\n\n{policy}"),
            test_of("Policy", "Policy.on(5)"),
        ),
        (
            "method of that name",
            "from app.rates import rate\n\n\nclass Policy:\n    def rate(self, n):\n        return n\n\n    on = rate\n"
                .to_string(),
            test_of("Policy", "Policy().on(5)"),
        ),
        (
            "attribute of the function only",
            "from app.rates import rate\n\n\nclass Policy:\n    label = rate.__name__\n"
                .to_string(),
            test_of("Policy", "Policy.label"),
        ),
    ] {
        let reading = check("", &user, &test)?;
        if reading.class != "no_static_path" || !reading.limit.is_empty() {
            wrong.push((case, reading.class, reading.limit, reading.missing));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}
