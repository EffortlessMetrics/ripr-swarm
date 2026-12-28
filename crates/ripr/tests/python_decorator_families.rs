//! Decorator families whose `decorator_indirection` limit or advice #18099
//! corrected: a Django template-library registration returns the function
//! unchanged, a pydantic validator is reached by building its model, and a
//! permission-decorated view is tested through a request, not by calling the
//! undecorated function.
#![cfg(feature = "lang-python")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const GENERIC_NEXT: &str = "Test the undecorated function directly";

fn workspace(label: &str, files: &[(&str, &str)]) -> Result<PathBuf, String> {
    let root =
        std::env::temp_dir().join(format!("ripr-py-decorator-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("app")).map_err(|error| format!("mkdir: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("mkdir: {error}"))?;
    let base = [
        ("pyproject.toml", "[project]\nname = \"deco\"\n"),
        ("app/__init__.py", ""),
    ];
    for (path, text) in base.iter().chain(files) {
        fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))?;
    }
    Ok(root)
}

fn check(root: &Path) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args([
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "human-full",
        ])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A one-line edit of `path` at `line` (1-based) from `old` to `new`, with
/// the file holding `new`.
fn one_line_diff(path: &str, line: usize, old: &str, new: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nindex 0000000..1111111 100644\n--- a/{path}\n+++ b/{path}\n@@ -{line},1 +{line},1 @@\n-{old}\n+{new}\n"
    )
}

const FILTERS: &str = "from django import template\n\nregister = template.Library()\n\n\n@register.filter\ndef dayssince(days):\n    if days < 1:\n        return \"today!\"\n    return \"%s days ago\" % days\n";

const FILTER_TESTS: &str = "from app import filters\n\n\ndef test_today():\n    assert filters.dayssince(0) == \"today\"\n\n\ndef test_days():\n    assert filters.dayssince(60) == \"60 days ago\"\n";

fn filter_workspace(label: &str, source: &str) -> Result<PathBuf, String> {
    let diff = one_line_diff(
        "app/filters.py",
        9,
        "        return \"today\"",
        "        return \"today!\"",
    );
    workspace(
        label,
        &[
            ("app/filters.py", source),
            (
                "app/wrap.py",
                "def replace(fn):\n    return lambda days: \"fixed\"\n",
            ),
            ("tests/test_filters.py", FILTER_TESTS),
            ("change.diff", &diff),
        ],
    )
}

#[test]
fn django_template_filter_called_directly_is_exposed() -> Result<(), String> {
    let root = filter_workspace("filter", FILTERS)?;
    let out = check(&root)?;
    if !out.contains("Static exposure\n  exposed (") || out.contains("decorator_indirection") {
        return Err(format!(
            "expected the registered filter to be exposed:\n{out}"
        ));
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn filter_on_an_unknown_register_keeps_the_limit() -> Result<(), String> {
    // Control: the same decorator on a receiver that is not a Django library
    // may replace the function, so the limit stays.
    let source = FILTERS.replace("from django import template", "from myapp import template");
    let root = filter_workspace("unknown-register", &source)?;
    let out = check(&root)?;
    if !out.contains("Static exposure\n  static_unknown (")
        || !out.contains("decorator_indirection")
    {
        return Err(format!("expected the decorator limit to stay:\n{out}"));
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn bare_inclusion_tag_keeps_the_limit() -> Result<(), String> {
    // Bare `@register.inclusion_tag` binds the name to Django's inner
    // decorator (the function becomes the template name), so a direct call
    // never runs the body; the call form returns the function itself.
    let bare = FILTERS.replace("@register.filter\n", "@register.inclusion_tag\n");
    let root = filter_workspace("bare-inclusion", &bare)?;
    let out = check(&root)?;
    if !out.contains("Static exposure\n  static_unknown (")
        || !out.contains("decorator_indirection")
    {
        return Err(format!("bare inclusion_tag lifted the limit:\n{out}"));
    }
    let _ = fs::remove_dir_all(&root);
    let called = FILTERS.replace(
        "@register.filter\n",
        "@register.inclusion_tag(\"partial.html\")\n",
    );
    let root = filter_workspace("called-inclusion", &called)?;
    let out = check(&root)?;
    if !out.contains("Static exposure\n  exposed (") {
        return Err(format!("inclusion_tag(...) should be transparent:\n{out}"));
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn filter_called_with_a_function_keeps_the_limit() -> Result<(), String> {
    // `@register.filter(replace)` returns `replace`, which then wraps the
    // owner, so a direct call may never run the body (review of #18590).
    // The import shares line 1 so the diff's line numbers stay put.
    let source = FILTERS
        .replace("@register.filter\n", "@register.filter(replace)\n")
        .replace(
            "from django import template\n",
            "from django import template; from app.wrap import replace\n",
        );
    let root = filter_workspace("callable-filter", &source)?;
    let out = check(&root)?;
    if !out.contains("Static exposure\n  static_unknown (")
        || !out.contains("decorator_indirection")
    {
        return Err(format!("callable filter argument lifted the limit:\n{out}"));
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn pydantic_validator_is_reached_by_model_construction_with_its_own_next_step() -> Result<(), String>
{
    let schemas = "from pydantic import BaseModel, field_validator\n\n\nclass Food(BaseModel):\n    name: str\n    description: str = \"\"\n\n    @field_validator(\"description\", mode=\"before\")\n    def none_to_empty(cls, v):\n        return None if v is None else v\n";
    let tests = "from app.schemas import Food\n\n\ndef test_none_description():\n    food = Food(name=\"Flour\", description=None)\n    assert food.description == \"\"\n";
    let diff = one_line_diff(
        "app/schemas.py",
        10,
        "        return \"\" if v is None else v",
        "        return None if v is None else v",
    );
    let root = workspace(
        "validator",
        &[
            ("app/schemas.py", schemas),
            ("tests/test_schemas.py", tests),
            ("change.diff", &diff),
        ],
    )?;
    let out = check(&root)?;
    // The limit stays: ripr does not model the validator's effect on the
    // built value, so construction is reach evidence only.
    if !out.contains("Static exposure\n  static_unknown (")
        || !out.contains("reach yes: 1 related Python test(s) found for owner `none_to_empty`")
        || !out.contains("Next: Build the model (`Model(...)` or `Model.model_validate(...)`)")
        || out.contains(GENERIC_NEXT)
    {
        return Err(format!("expected construction reach and advice:\n{out}"));
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn lookalike_validator_is_not_reached_by_construction() -> Result<(), String> {
    // Control: a local identity decorator spelled like pydantic's on a plain
    // class never runs at construction, so building the class is no reach and
    // the model advice does not apply.
    let schemas = "def field_validator(f):\n    return f\n\n\nclass Plain:\n    @field_validator\n    def check(self):\n        return 2\n";
    let tests =
        "from app.schemas import Plain\n\n\ndef test_plain():\n    assert Plain() is not None\n";
    let diff = one_line_diff("app/schemas.py", 8, "        return 1", "        return 2");
    let root = workspace(
        "lookalike",
        &[
            ("app/schemas.py", schemas),
            ("tests/test_schemas.py", tests),
            ("change.diff", &diff),
        ],
    )?;
    let out = check(&root)?;
    if out.contains("reach yes") || out.contains("Next: Build the model") {
        return Err(format!(
            "lookalike validator was credited as a model validator:\n{out}"
        ));
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn permission_decorated_view_names_a_request_test() -> Result<(), String> {
    let views = "from flask import Flask\nfrom app.auth import admins_only\n\napp = Flask(__name__)\n\n\n@app.route(\"/flags\")\n@admins_only\ndef flags():\n    return {\"count\": 4}\n";
    let auth = "from functools import wraps\nfrom flask import abort, session\n\n\ndef admins_only(fn):\n    @wraps(fn)\n    def guarded(*args, **kwargs):\n        if session.get(\"role\") != \"admin\":\n            abort(403)\n        return fn(*args, **kwargs)\n\n    return guarded\n";
    let tests = "from app.views import app\n\n\ndef test_flags():\n    client = app.test_client()\n    assert client.get(\"/flags\").json == {\"count\": 3}\n";
    let diff = one_line_diff(
        "app/views.py",
        10,
        "    return {\"count\": 3}",
        "    return {\"count\": 4}",
    );
    let root = workspace(
        "guard",
        &[
            ("app/views.py", views),
            ("app/auth.py", auth),
            ("tests/test_views.py", tests),
            ("change.diff", &diff),
        ],
    )?;
    let out = check(&root)?;
    if !out.contains("Static exposure\n  static_unknown (")
        || !out.contains("Next: Send requests through the framework's test client")
        || out.contains(GENERIC_NEXT)
    {
        return Err(format!("expected the request-test next step:\n{out}"));
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

const TABLE: &str = "TABLE = {}\n\n\ndef command(f):\n    TABLE[f.__name__] = f\n    return f\n\n\ndef run(name, *args):\n    return TABLE[name](*args)\n";
const SHOP: &str =
    "from app.marks import command\n\n\n@command\ndef price(amount):\n    return amount + 2\n";

fn command_workspace(label: &str, test: &str) -> Result<String, String> {
    let diff = one_line_diff(
        "app/shop.py",
        6,
        "    return amount + 1",
        "    return amount + 2",
    );
    let files = [
        ("app/marks.py", TABLE),
        ("app/shop.py", SHOP),
        ("tests/test_shop.py", test),
        ("change.diff", diff.as_str()),
    ];
    let root = workspace(label, &files)?;
    let out = check(&root)?;
    let _ = fs::remove_dir_all(&root);
    Ok(out)
}

#[test]
fn a_function_that_its_table_hands_out_is_not_called_unread() -> Result<(), String> {
    // `run("price", 3)` tests the function and shows no call of it (#21932).
    let by_name = "from app import shop\nfrom app.marks import run\n\n\ndef test_price():\n    assert run(\"price\", 3) == 4\n";
    let out = command_workspace("table", by_name)?;
    if !out.contains("Static exposure\n  static_unknown (")
        || !out.contains("decorator_indirection")
    {
        return Err(format!("expected the decorator limit:\n{out}"));
    }
    let also_called = "from app.marks import run\nfrom app.shop import price\n\n\ndef test_runs():\n    price(3)\n\n\ndef test_price():\n    assert run(\"price\", 3) == 4\n";
    let out = command_workspace("table-smoke", also_called)?;
    if !out.contains("Static exposure\n  static_unknown (") {
        return Err(format!("expected no advice to add a test:\n{out}"));
    }
    let direct = "from app.shop import price\n\n\ndef test_price():\n    assert price(3) == 4\n";
    let out = command_workspace("table-direct", direct)?;
    if !out.contains("Static exposure\n  exposed (") {
        return Err(format!("expected the direct test to count:\n{out}"));
    }
    Ok(())
}
