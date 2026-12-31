//! A helper that only class methods call is reached by the tests that call
//! those methods on an instance of the class (#23362; RIPR-SPEC-0028).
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

const HELPER: &str = "def rate(n):\n    if n >= 5:\n        return 1\n    return 0\n";
const IMPORT: &str = "from app.rates import rate\n\n\n";
const STORE: &str = "class Store:\n    def go(self, n):\n        return rate(n)\n";
const DIRECT: &str =
    "from app.use import Store\n\n\ndef test_go():\n    assert Store().go(5) == 1\n";

/// The changed comparison in `rate`, with `extra` appended to its file, `user`
/// as `app/use.py` and `test` as the only test file: its class, its limit, the
/// related tests, and what the first lines of the finding say is missing.
fn check(extra: &str, user: &str, test: &str) -> Result<(String, String, usize, String), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-method-entries-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    for (name, text) in [
        (
            "pyproject.toml",
            "[project]\nname = 'app'\nversion = '0'\n".to_string(),
        ),
        ("app/__init__.py", String::new()),
        ("app/rates.py", format!("{HELPER}{extra}")),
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
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("no class in {text}"))?;
    Ok((
        class.to_string(),
        finding["static_limit_kind"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        finding["related_tests"].as_array().map_or(0, Vec::len),
        finding["missing"].to_string(),
    ))
}

#[test]
fn a_test_that_calls_the_method_on_its_class_reaches_the_helper() -> Result<(), String> {
    let through_function = "def mid(n):\n    return rate(n)\n\n\nclass Store:\n    def go(self, n):\n        return mid(n)\n";
    let through_private = "class Store:\n    def _in(self, n):\n        return rate(n)\n\n    def go(self, n):\n        return self._in(n)\n";
    let user = |body: &str| format!("{IMPORT}{body}");
    let local = "from app.use import Store\n\n\ndef test_go():\n    store = Store()\n    assert store.go(5) == 1\n";
    let fixture = "import pytest\nfrom app.use import Store\n\n\n@pytest.fixture\ndef store():\n    return Store()\n\n\ndef test_go(store):\n    assert store.go(5) == 1\n";
    let qualified = "from app import use\n\n\ndef test_go():\n    assert use.Store().go(5) == 1\n";
    let mut wrong = Vec::new();
    for (case, user, test) in [
        ("inline", user(STORE), DIRECT),
        ("local", user(STORE), local),
        ("fixture", user(STORE), fixture),
        ("module", user(STORE), qualified),
        ("function between", user(through_function), DIRECT),
        ("private method between", user(through_private), DIRECT),
        (
            "helper through its module",
            format!("from app import rates\n\n\n{STORE}").replace("rate(n)", "rates.rate(n)"),
            DIRECT,
        ),
        (
            "import in the method",
            STORE.replace("return", "from app.rates import rate\n        return"),
            DIRECT,
        ),
    ] {
        let reading = check("", &user, test)?;
        if (reading.0.as_str(), reading.1.as_str(), reading.2)
            != ("static_unknown", "missing_import_graph", 1)
            || !reading.3.contains("`Store.go (app/use.py)`")
        {
            wrong.push((case, reading));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    // Everything in the helper's own file: the private step alone is new.
    let (class, limit, related, missing) = check(
        &format!("\n\n{through_private}"),
        "",
        &DIRECT.replace("app.use", "app.rates"),
    )?;
    assert_eq!(
        (class.as_str(), limit.as_str(), related),
        ("static_unknown", "python_transitive_reach_unresolved", 1),
        "{missing}"
    );
    Ok(())
}

#[test]
fn a_method_of_that_name_alone_reaches_nothing() -> Result<(), String> {
    let user = format!("{IMPORT}{STORE}");
    let mut wrong = Vec::new();
    for (case, user, test) in [
        (
            "bare call",
            user.as_str(),
            "from other import go\n\n\ndef test_go():\n    assert go(5) == 1\n",
        ),
        (
            "another object",
            user.as_str(),
            "from app.use import Store\n\n\ndef test_go(cart):\n    assert Store\n    assert cart.go(5) == 1\n",
        ),
        (
            "class of another module",
            user.as_str(),
            "from other import Store\n\n\ndef test_go():\n    assert Store().go(5) == 1\n",
        ),
        (
            "another method",
            user.as_str(),
            "from app.use import Store\n\n\ndef test_go():\n    assert Store().stay(5) == 1\n",
        ),
        (
            "method replaced",
            user.as_str(),
            "from app.use import Store\n\n\ndef test_go():\n    Store.go = lambda self, n: 1\n    assert Store().go(5) == 1\n",
        ),
        (
            "helper of another module",
            "from other import rate\n\n\nclass Store:\n    def go(self, n):\n        return rate(n)\n",
            DIRECT,
        ),
        (
            "helper not called",
            "from app.rates import rate\n\n\nclass Store:\n    def go(self, n):\n        return rate\n",
            DIRECT,
        ),
    ] {
        let (class, _, related, missing) = check("", user, test)?;
        // Where the test file itself uses the class, "ripr cannot tell" is an
        // honest answer too (#23080), as long as no test is named.
        let unclear = matches!(
            case,
            "another object" | "method replaced" | "helper not called"
        ) && class == "static_unknown";
        if related != 0 || !(unclear || class == "no_static_path") {
            wrong.push((case, class, related, missing));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}
