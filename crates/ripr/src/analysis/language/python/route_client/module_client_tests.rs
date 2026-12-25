#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #20397: a client the test module builds once at its top level is read
//! like the client a fixture returns; anything that may give the test
//! another client or application leaves it unidentified.

use crate::analysis::language::python::fixtures_tests::workspace;
use crate::analysis::language::python::related_tests::{
    PythonRelationKind, related_test_candidates,
};
use crate::analysis::language::python::*;
use std::path::Path;

const MAIN: &str = "from fastapi import FastAPI\n\napp = FastAPI()\n\n\n@app.get(\"/ping\")\ndef ping():\n    return {\"status\": \"up\"}\n";
const OTHER: &str = "from fastapi import FastAPI\n\napp = FastAPI()\n\n\n@app.get(\"/ping\")\ndef pong():\n    return {\"status\": \"down\"}\n";
const BODY: &str =
    "    response = client.get(\"/ping\")\n    assert response.json()[\"status\"] == \"up\"\n";

fn module(setup: &str, test: &str) -> String {
    format!(
        "from fastapi.testclient import TestClient\nfrom main import app\n\n{setup}\n\n\n{test}"
    )
}

fn finding(files: &[(&str, &str)]) -> Result<(Finding, Option<PythonRelationKind>), String> {
    let mut all = vec![("main.py", MAIN), ("other.py", OTHER)];
    all.extend_from_slice(files);
    let (owners, tests) = workspace(&all);
    let ping = owners
        .iter()
        .find(|owner| owner.name == "ping")
        .ok_or_else(|| "the fixture must hold `ping`".to_string())?;
    let relation = related_test_candidates(ping, &tests)
        .first()
        .map(|candidate| candidate.relation);
    let finding = classify::classify_change_with_source(
        Path::new("main.py"),
        8,
        "    return {\"status\": \"up\"}",
        Some("    return {\"status\": \"ok\"}"),
        &owners,
        &tests,
        Some(MAIN),
    )
    .ok_or_else(|| "the changed line must classify".to_string())?;
    Ok((finding, relation))
}

fn assert_identified(files: &[(&str, &str)], case: &str) -> Result<(), String> {
    let (finding, relation) = finding(files)?;
    assert_eq!(
        relation,
        Some(PythonRelationKind::ApiClientRouteCall),
        "{case}"
    );
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{case}: {:?}",
        finding.evidence
    );
    Ok(())
}

fn assert_unidentified(files: &[(&str, &str)], case: &str) -> Result<(), String> {
    let (finding, relation) = finding(files)?;
    assert_ne!(
        relation,
        Some(PythonRelationKind::ApiClientRouteCall),
        "{case}"
    );
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "{case}: {:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn a_client_built_once_at_module_level_is_identified() -> Result<(), String> {
    for (setup, name) in [
        ("client = TestClient(app)", "client"),
        (
            "client = TestClient(app=app, base_url=\"http://x\")",
            "client",
        ),
        ("client: TestClient = TestClient(\n    app,\n)", "client"),
        ("api = TestClient(app)", "api"),
    ] {
        let body = BODY.replace("client", name);
        let test = module(setup, &format!("def test_ping():\n{body}"));
        assert_identified(&[("test_main.py", &test)], setup)?;
    }
    let method = module(
        "client = TestClient(app)",
        "class TestPing:\n    def test_ping(self):\n        response = client.get(\"/ping\")\n        assert response.json()[\"status\"] == \"up\"\n",
    );
    assert_identified(&[("test_main.py", &method)], "a test method")
}

#[test]
fn a_client_over_another_application_is_not_identified() -> Result<(), String> {
    let test = module(
        "client = TestClient(app)",
        &format!("def test_ping():\n{BODY}"),
    )
    .replace("from main import app", "from other import app");
    assert_unidentified(&[("test_main.py", &test)], "another module's app")?;
    for setup in [
        "app = make()\nclient = TestClient(app)",
        "client = TestClient(app)\napp = make()",
        "client = TestClient(make().app)",
        "client = make(TestClient(app))",
    ] {
        let test = module(setup, &format!("def test_ping():\n{BODY}"));
        assert_unidentified(&[("test_main.py", &test)], setup)?;
    }
    Ok(())
}

#[test]
fn a_client_that_can_be_rebound_is_not_identified() -> Result<(), String> {
    for setup in [
        "client = TestClient(app)\nclient = make()",
        "if DEBUG:\n    client = TestClient(app)\nelse:\n    client = make()",
        "client = TestClient(app)\n\n\ndef swap():\n    global client\n    client = make()",
        "client = TestClient(app)\nclient.app = make()",
        "client = TestClient(app)\nclient.get = make()",
        "client = TestClient(app)\nsetattr(client, \"app\", make())",
        "from helpers import *\n\nclient = TestClient(app)",
    ] {
        let test = module(setup, &format!("def test_ping():\n{BODY}"));
        assert_unidentified(&[("test_main.py", &test)], setup)?;
    }
    Ok(())
}

#[test]
fn a_name_the_test_shadows_is_not_the_modules_client() -> Result<(), String> {
    for test in [
        format!("def test_ping(client):\n{BODY}"),
        format!("def test_ping(client=make()):\n{BODY}"),
        format!("def test_ping():\n    client = make()\n{BODY}"),
        format!("def test_ping():\n    from helpers import client\n{BODY}"),
        format!("def test_ping():\n    with make() as client:\n        pass\n{BODY}"),
        format!("def test_ping():\n    from other import app\n{BODY}"),
    ] {
        let source = module("client = TestClient(app)", &test);
        assert_unidentified(&[("test_main.py", &source)], &test)?;
    }
    Ok(())
}

#[test]
fn a_fixture_or_conftest_that_may_change_the_client_leaves_it_unidentified() -> Result<(), String> {
    let plain = format!("def test_ping():\n{BODY}");
    let autouse = module(
        "client = TestClient(app)\n\n\n@pytest.fixture(autouse=True)\ndef swapped():\n    swap(client)",
        &plain,
    )
    .replace("from main", "import pytest\nfrom main");
    assert_unidentified(
        &[("test_main.py", &autouse)],
        "autouse fixture uses the client",
    )?;
    let requested = module(
        "client = TestClient(app)\n\n\n@pytest.fixture\ndef swapped():\n    app.router = make()",
        &format!("def test_ping(swapped):\n{BODY}"),
    )
    .replace("from main", "import pytest\nfrom main");
    assert_unidentified(
        &[("test_main.py", &requested)],
        "requested fixture uses the app",
    )?;
    let harmless = module(
        "client = TestClient(app)\n\n\n@pytest.fixture(autouse=True)\ndef signed_in():\n    client.post(\"/login\")",
        &plain,
    )
    .replace("from main", "import pytest\nfrom main");
    assert_identified(
        &[("test_main.py", &harmless)],
        "a fixture that only sends requests",
    )
}
