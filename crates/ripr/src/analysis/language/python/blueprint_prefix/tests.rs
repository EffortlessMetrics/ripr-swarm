//! #17647: a Flask blueprint's `url_prefix` is part of its routes' paths.
use super::super::owners_tests::{extract_owners, extract_tests};
use super::super::related_tests::{PythonRelationKind, related_test_relation};
use std::path::Path;

const AUTH: &str = "from flask import Blueprint\nfrom flask import request\n\nbp = Blueprint(\"auth\", __name__, url_prefix=\"/auth\")\n\n\n@bp.route(\"/register\", methods=(\"POST\",))\ndef register():\n    error = None\n    if not request.form.get(\"username\"):\n        error = \"Username is required.\"\n    return error or \"ok\"\n";

const TEST: &str = "import pytest\n\nfrom app import create_app\n\n\n@pytest.fixture\ndef client():\n    return create_app().test_client()\n\n\ndef test_register_requires_username(client):\n    response = client.post(\"/auth/register\", data={\"username\": \"\"})\n    assert response.data == b\"Username is required.\"\n";

fn route_paths(source: &str) -> Vec<String> {
    extract_owners(Path::new("app/auth.py"), source)
        .into_iter()
        .find(|owner| owner.name == "register")
        .map(|owner| owner.route_paths)
        .unwrap_or_default()
}

fn relation(source: &str) -> Option<PythonRelationKind> {
    let owners = extract_owners(Path::new("app/auth.py"), source);
    let owner = owners.iter().find(|owner| owner.name == "register")?;
    let tests = extract_tests(Path::new("tests/test_auth.py"), TEST);
    let test = tests.first()?;
    related_test_relation(test, owner)
}

#[test]
fn a_blueprint_url_prefix_joins_the_route_path() {
    assert_eq!(route_paths(AUTH), vec!["/auth/register".to_string()]);
    assert!(relation(AUTH).is_some(), "the prefixed request relates");
    // Flask joins with exactly one slash, and an empty rule is the prefix.
    let trailing = AUTH.replace("url_prefix=\"/auth\"", "url_prefix=\"/auth/\"");
    assert_eq!(route_paths(&trailing), vec!["/auth/register".to_string()]);
    let module_style = AUTH
        .replace("from flask import Blueprint\n", "import flask\n")
        .replace("bp = Blueprint(", "bp = flask.Blueprint(");
    assert_eq!(
        route_paths(&module_style),
        vec!["/auth/register".to_string()]
    );
}

#[test]
fn an_unreadable_blueprint_keeps_the_decorator_path() {
    for source in [
        // No prefix.
        AUTH.replace(", url_prefix=\"/auth\"", ""),
        // A computed prefix.
        AUTH.replace("url_prefix=\"/auth\"", "url_prefix=PREFIX"),
        // Rebound after the assignment.
        AUTH.replace("\n\n\n@bp.route", "\nbp = other\n\n\n@bp.route"),
        // `Blueprint` not imported from flask.
        AUTH.replace(
            "from flask import Blueprint\n",
            "from mylib import Blueprint\n",
        ),
        // Keyword forwarding.
        AUTH.replace("url_prefix=\"/auth\"", "url_prefix=\"/auth\", **opts"),
        // A relative import names a project-local `flask` module.
        AUTH.replace(
            "from flask import Blueprint\n",
            "from .flask import Blueprint\n",
        ),
        AUTH.replace(
            "from flask import Blueprint\n",
            "from ..flask import Blueprint\n",
        ),
        // `Blueprint` bound again after the flask import: the later binding
        // is what the call reads.
        AUTH.replace(
            "from flask import request\n",
            "from flask import request\nfrom mylib import Blueprint\n",
        ),
        // The `flask` module name rebound before `flask.Blueprint(...)` runs.
        AUTH.replace(
            "from flask import Blueprint\n",
            "import flask\nflask = other\n",
        )
        .replace("bp = Blueprint(", "bp = flask.Blueprint("),
    ] {
        assert_eq!(
            route_paths(&source),
            vec!["/register".to_string()],
            "{source}"
        );
    }
}
