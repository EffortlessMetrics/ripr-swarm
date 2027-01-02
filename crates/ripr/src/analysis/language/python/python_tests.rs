#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::owners_tests::{extract_owners, extract_tests};
use super::source_facts::{PythonSourceFactKind, PythonSourceFacts};
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start, text_for_range};
use super::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

// --------------------------------------------------------------
// Coverage-pinning tests below.
//
// These exercise previously uncovered branches in this file:
// assertion harvesting through nested control flow (if/for/while/
// with/try/match), additional oracle dispatch arms, probe-shape
// classification arms (elif, while, for, match, case, except*,
// finally, try:, with raises, await call, assign-from-call,
// mock initializer), call-boundary helpers, comment / string
// suppression in body scanning, path / file helpers, the
// workspace walker, and a real end-to-end `analyze_diff` call
// that emits findings against an on-disk fixture workspace.
// --------------------------------------------------------------

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create_dir_all({}): {err}", parent.display()))?;
    }
    std::fs::write(path, contents).map_err(|err| format!("write({}): {err}", path.display()))?;
    Ok(())
}

fn unique_tempdir(label: &str) -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| format!("system time: {err}"))?
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ripr-python-coverage-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("create_dir_all({}): {err}", dir.display()))?;
    Ok(dir)
}

fn assertion_oracles(source: &str) -> Vec<(OracleKind, OracleStrength)> {
    let tests = extract_tests(Path::new("tests/test_inline.py"), source);
    let mut out = Vec::new();
    for test in tests {
        for assertion in test.assertions {
            out.push((assertion.oracle_kind, assertion.oracle_strength));
        }
    }
    out
}

fn assertion_shapes(source: &str) -> Vec<PythonOracleShape> {
    let tests = extract_tests(Path::new("tests/test_inline.py"), source);
    let mut out = Vec::new();
    for test in tests {
        for assertion in test.assertions {
            out.push(assertion.oracle_shape);
        }
    }
    out
}

fn source_fact_kind_names(facts: &PythonSourceFacts) -> BTreeSet<&'static str> {
    facts.facts.iter().map(|fact| fact.kind.as_str()).collect()
}

#[test]
fn extract_source_facts_covers_python_static_fact_shapes() -> Result<(), String> {
    let source = r#"
import logging

logger = logging.getLogger(__name__)
MODULE_STATE = {"status": "pending", "items": [1], "tags": {"new"}}

@dataclass
class Invoice:
    status: str = "pending"

    @classmethod
    def from_total(cls, total, threshold=10):
        invoice = cls()
        invoice.status = "paid" if total >= threshold and total != 0 else "pending"
        if total >= threshold and total != 0:
            print("paid")
            logger.warning("paid")
            return {"status": invoice.status, "items": [total], "tags": {"paid"}}
        raise ValueError("too low")

def summarize(invoice):
    return f"status={invoice.status}"
"#;

    let facts = extract_source_facts(Path::new("src/invoice.py"), source);
    let kinds = source_fact_kind_names(&facts);
    let expected = [
        "module",
        "class",
        "function",
        "method",
        "decorator",
        "parameter",
        "return",
        "raise",
        "predicate",
        "comparison",
        "boolean_expression",
        "call",
        "assignment",
        "attribute_write",
        "dict_literal",
        "list_literal",
        "set_literal",
        "string_literal",
        "print_call",
        "log_call",
    ];
    for kind in expected {
        if !kinds.contains(kind) {
            return Err(format!("expected source fact kind `{kind}`, got {kinds:?}"));
        }
    }

    if facts.language != "python" {
        return Err(format!(
            "expected python language metadata, got {}",
            facts.language
        ));
    }
    if facts.file != Path::new("src/invoice.py") {
        return Err(format!("expected file metadata, got {:?}", facts.file));
    }
    if !facts.limitations.is_empty() {
        return Err(format!(
            "valid source should not emit limitations: {:?}",
            facts.limitations
        ));
    }
    if !facts
        .owners
        .iter()
        .any(|owner| owner.qualified_name == "Invoice.from_total")
    {
        return Err(format!("expected method owner, got {:?}", facts.owners));
    }
    let method_return = facts
        .facts
        .iter()
        .find(|fact| {
            fact.kind == PythonSourceFactKind::Return
                && fact.owner.as_deref() == Some("Invoice.from_total")
        })
        .ok_or_else(|| "expected return fact owned by Invoice.from_total".to_string())?;
    if method_return.start_line == 0 || method_return.end_line < method_return.start_line {
        return Err(format!("invalid return span: {:?}", method_return));
    }
    if !method_return.text.starts_with("return {") {
        return Err(format!(
            "expected trimmed return text, got {:?}",
            method_return.text
        ));
    }
    Ok(())
}

#[test]
fn extract_source_facts_reports_malformed_python_as_named_limit() -> Result<(), String> {
    let facts = extract_source_facts(Path::new("src/oops.py"), "def broken(:\n    pass\n");
    if !facts.facts.is_empty() {
        return Err(format!(
            "malformed source should not emit facts, got {:?}",
            facts.facts
        ));
    }
    let limit = facts
        .limitations
        .first()
        .ok_or_else(|| "expected unsupported_syntax limitation".to_string())?;
    if limit.kind != StaticLimitKind::UnsupportedSyntax {
        return Err(format!("expected unsupported_syntax, got {:?}", limit.kind));
    }
    if !limit
        .evidence
        .starts_with("source_fact_parse_error: parse_error:")
    {
        return Err(format!(
            "expected named parse evidence, got {}",
            limit.evidence
        ));
    }
    if !limit
        .missing
        .contains("malformed Python prevented source-fact extraction")
    {
        return Err(format!(
            "expected actionable missing text, got {}",
            limit.missing
        ));
    }
    Ok(())
}

#[test]
fn collect_assertions_walks_control_flow_bodies() -> Result<(), String> {
    let source = r#"
def test_walks_control_flow():
    if value:
        assert value == 1
    else:
        assert value == 2
    for item in items:
        assert item == 0
    else:
        assert items == []
    while count:
        assert count == 5
    else:
        assert count == 0
    with open("p") as f:
        assert f.read() == "ok"
    try:
        assert raw == 7
    except ValueError:
        assert handled == 8
    else:
        assert orelse == 9
    finally:
        assert finalbody == 10
    match value:
        case 1:
            assert value == 11
        case _:
            assert value == 12
"#;
    let tests = extract_tests(Path::new("tests/test_walks.py"), source);
    if tests.len() != 1 {
        return Err(format!("expected single test, got {}", tests.len()));
    }
    let exact = tests[0]
        .assertions
        .iter()
        .filter(|assertion| assertion.oracle_kind == OracleKind::ExactValue)
        .count();
    // Every assert above uses `==`, so each must surface as ExactValue.
    if exact < 12 {
        return Err(format!(
            "expected at least 12 exact-value assertions across nested control flow, got {exact}"
        ));
    }
    Ok(())
}

#[test]
fn collect_assertions_walks_try_star_and_async_for_and_async_with() -> Result<(), String> {
    let source = r#"
async def test_walks_async_and_try_star():
    async for chunk in stream:
        assert chunk == "ok"
    async with lock:
        assert held == 1
    try:
        await do()
    except* RuntimeError:
        assert grouped == 2
"#;
    let tests = extract_tests(Path::new("tests/test_async.py"), source);
    if tests.len() != 1 {
        return Err(format!("expected single async test, got {}", tests.len()));
    }
    let kinds: Vec<&OracleKind> = tests[0]
        .assertions
        .iter()
        .map(|assertion| &assertion.oracle_kind)
        .collect();
    if kinds.len() < 3 {
        return Err(format!("expected three nested asserts, got {:?}", kinds));
    }
    if !kinds.iter().all(|kind| **kind == OracleKind::ExactValue) {
        return Err(format!(
            "expected all nested asserts to be exact-value, got {:?}",
            kinds
        ));
    }
    Ok(())
}

#[test]
fn collect_with_item_assertions_extracts_pytest_raises_in_context() -> Result<(), String> {
    let source = r#"
import pytest

def test_with_item_assertion():
    with pytest.raises(ValueError):
        do_thing()
"#;
    let oracles = assertion_oracles(source);
    if !oracles.iter().any(|(kind, strength)| {
        matches!(kind, OracleKind::BroadError) && *strength == OracleStrength::Weak
    }) {
        return Err(format!(
            "expected pytest.raises(...) context manager to register BroadError oracle, got {:?}",
            oracles
        ));
    }
    Ok(())
}

#[test]
fn collect_with_item_assertions_treats_pytest_raises_match_as_exact_error() -> Result<(), String> {
    let source = r#"
import pytest

def test_with_item_assertion():
    with pytest.raises(ValueError, match="positive required"):
        do_thing()
"#;
    let oracles = assertion_oracles(source);
    if !oracles.iter().any(|(kind, strength)| {
        matches!(kind, OracleKind::ExactErrorVariant) && *strength == OracleStrength::Strong
    }) {
        return Err(format!(
            "expected pytest.raises(..., match=...) to register ExactErrorVariant oracle, got {:?}",
            oracles
        ));
    }
    Ok(())
}

#[test]
fn pytest_oracle_shapes_cover_repair_routing_categories() -> Result<(), String> {
    let source = r#"
from pytest import raises

def test_pytest_shapes(client, caplog, capsys, monkeypatch):
    assert calculate(2) == 3
    assert amount >= threshold
    with raises(ValueError):
        fail()
    assert result["status"] == "paid"
    assert "expired" in caplog.text
    assert (caplog.text or captured.stdout) == "expired"
    assert caplog.text.lower == "expired"
    assert (result.kind or result["kind"]) == "paid"
    assert capsys.readouterr().out == "ok\n"
    assert response.status_code == 422
    assert response.json()["detail"] == "coupon expired"
    assert flag
    assert_valid(result)
"#;
    let tests = extract_tests(Path::new("tests/test_shapes.py"), source);
    let test = tests
        .first()
        .ok_or_else(|| "expected pytest test to be extracted".to_string())?;
    assert_eq!(
        test.fixtures,
        vec![
            "caplog".to_string(),
            "capsys".to_string(),
            "client".to_string(),
            "monkeypatch".to_string()
        ]
    );

    let helper_shapes = assertion_shapes(source);
    if helper_shapes.len() != test.assertions.len() {
        return Err(format!(
            "shape helper should see same assertions, got helper={} direct={}",
            helper_shapes.len(),
            test.assertions.len()
        ));
    }
    let shapes: BTreeSet<_> = helper_shapes.into_iter().collect();
    for expected in [
        PythonOracleShape::ExactAssertion,
        PythonOracleShape::BoundaryAssertion,
        PythonOracleShape::ExceptionAssertion,
        PythonOracleShape::FieldAssertion,
        PythonOracleShape::OutputAssertion,
        PythonOracleShape::StatusCodeAssertion,
        PythonOracleShape::BroadSmokeAssertion,
        PythonOracleShape::UnknownCustomHelper,
    ] {
        if !shapes.contains(&expected) {
            return Err(format!(
                "expected oracle shape `{}` in {:?}",
                expected.as_str(),
                shapes
            ));
        }
    }
    Ok(())
}

#[test]
fn oracle_shape_names_are_stable() {
    let names: Vec<_> = [
        PythonOracleShape::ExactAssertion,
        PythonOracleShape::BoundaryAssertion,
        PythonOracleShape::ExceptionAssertion,
        PythonOracleShape::FieldAssertion,
        PythonOracleShape::OutputAssertion,
        PythonOracleShape::StatusCodeAssertion,
        PythonOracleShape::BroadSmokeAssertion,
        PythonOracleShape::MockExpectation,
        PythonOracleShape::UnknownCustomHelper,
    ]
    .into_iter()
    .map(PythonOracleShape::as_str)
    .collect();
    assert_eq!(
        names,
        vec![
            "exact_assertion",
            "boundary_assertion",
            "exception_assertion",
            "field_assertion",
            "output_assertion",
            "status_code_assertion",
            "broad_smoke_assertion",
            "mock_expectation",
            "unknown_custom_helper",
        ]
    );
}

#[test]
fn route_decorators_are_transparent_but_arbitrary_decorators_limit() {
    for decorator in [
        "app.get",
        "api.post",
        "router.patch",
        "checkout_router.delete",
        "admin_bp.route",
        "my_app.api_route",
        "api.websocket",
    ] {
        assert!(
            is_transparent_owner_decorator(decorator),
            "expected route decorator `{decorator}` to be transparent"
        );
    }

    for decorator in ["retry", "retry.with_backoff", "cache.get", "post"] {
        assert!(
            !is_transparent_owner_decorator(decorator),
            "expected non-route decorator `{decorator}` to remain a static limit"
        );
    }
}

#[test]
fn route_owner_collects_static_and_dynamic_route_metadata() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("app/checkout.py"),
        r#"
api = object()
prefix = "/v1"

def route_path():
    return "/checkout"

@api.post("/checkout")
def checkout():
    return {"detail": "ok"}

@api.get(route_path())
def dynamic_checkout():
    return {"detail": "ok"}

@api.post(prefix + "/checkout")
def expression_checkout():
    return {"detail": "ok"}
"#,
    );

    let checkout = owners
        .iter()
        .find(|owner| owner.name == "checkout")
        .ok_or_else(|| "expected checkout owner".to_string())?;
    assert_eq!(checkout.route_paths, vec!["/checkout".to_string()]);
    assert!(checkout.dynamic_route_decorators.is_empty());

    let dynamic = owners
        .iter()
        .find(|owner| owner.name == "dynamic_checkout")
        .ok_or_else(|| "expected dynamic_checkout owner".to_string())?;
    assert!(dynamic.route_paths.is_empty());
    assert_eq!(
        dynamic.dynamic_route_decorators,
        vec!["api.get".to_string()]
    );

    let expression = owners
        .iter()
        .find(|owner| owner.name == "expression_checkout")
        .ok_or_else(|| "expected expression_checkout owner".to_string())?;
    assert!(expression.route_paths.is_empty());
    assert_eq!(
        expression.dynamic_route_decorators,
        vec!["api.post".to_string()]
    );
    Ok(())
}

#[test]
fn api_client_route_relation_maps_client_calls_to_route_owner() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("app/checkout.py"),
        r#"
api = object()

@api.post("/checkout")
def checkout(payload):
    return {"detail": "coupon expired"}
"#,
    );
    let owner = owners
        .iter()
        .find(|owner| owner.name == "checkout")
        .ok_or_else(|| "expected checkout owner".to_string())?;
    let tests = extract_tests(
        Path::new("tests/test_checkout.py"),
        r#"
from starlette.testclient import TestClient
from app.checkout import api

def test_expired_coupon_response_smoke():
    client = TestClient(api)
    response = client.post("/checkout", json={"expired": True})
    assert response
"#,
    );

    let candidates = related_test_candidates(owner, &tests);
    let relation = candidates
        .first()
        .map(|candidate| candidate.relation)
        .ok_or_else(|| "expected related API client route candidate".to_string())?;
    assert_eq!(relation, PythonRelationKind::ApiClientRouteCall);
    assert!(relation.uses_oracle());

    let related = find_related_tests(owner, &tests, None);
    assert_eq!(related.len(), 1);
    assert_eq!(related[0].oracle_kind, OracleKind::SmokeOnly);
    assert_eq!(related[0].oracle_strength, OracleStrength::Smoke);
    Ok(())
}

#[test]
fn classify_change_uses_response_json_discriminator_for_api_route_returns() -> Result<(), String> {
    let source = r#"
api = object()

@api.post("/checkout")
def checkout(payload):
    if payload.get("expired"):
        return {"detail": "coupon expired"}
    return {"detail": "ok"}
"#;
    let owners = extract_owners(Path::new("app/checkout.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_checkout.py"),
        r#"
from starlette.testclient import TestClient
from app.checkout import api

def test_expired_coupon_response_smoke():
    client = TestClient(api)
    response = client.post("/checkout", json={"expired": True})
    assert response
"#,
    );

    let Some(finding) = classify_change(
        Path::new("app/checkout.py"),
        7,
        "        return {\"detail\": \"coupon expired\"}",
        &owners,
        &tests,
    ) else {
        return Err("changed route return inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        finding
            .activation
            .missing_discriminators
            .first()
            .map(|missing| missing.value.as_str()),
        Some("response.json()[\"detail\"] == \"coupon expired\"")
    );
    assert!(finding.evidence.iter().any(|entry| entry
        == "related_test_relation: api_client_route_call (test_expired_coupon_response_smoke)"));
    Ok(())
}

#[test]
fn classify_change_relates_path_parameter_route_to_concrete_client_call() -> Result<(), String> {
    let source = r#"
api = object()

@api.get("/items/{id}")
def item(id):
    return {"id": id, "ok": True}
"#;
    let owners = extract_owners(Path::new("app/items.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_items.py"),
        r#"
from starlette.testclient import TestClient
from app.items import api

def test_item_response():
    client = TestClient(api)
    response = client.get("/items/1")
    assert response.json()["ok"] == True
"#,
    );

    let Some(finding) = classify_change(
        Path::new("app/items.py"),
        6,
        "    return {\"id\": id, \"ok\": True}",
        &owners,
        &tests,
    ) else {
        return Err("changed route return inside owner should classify".to_string());
    };

    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    assert!(
        finding
            .evidence
            .iter()
            .any(|entry| entry
                == "related_test_relation: api_client_route_call (test_item_response)")
    );
    Ok(())
}

#[test]
fn classify_change_does_not_relate_typed_route_to_a_value_the_router_rejects() -> Result<(), String>
{
    let source = r#"
api = object()

@api.get("/items/{id:int}")
def item(id):
    return {"id": id, "ok": True}
"#;
    let owners = extract_owners(Path::new("app/items.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_items.py"),
        r#"
def test_item_rejects_text_id(client):
    response = client.get("/items/nope")
    assert response.status_code == 404
"#,
    );

    let finding = classify_change(
        Path::new("app/items.py"),
        6,
        "    return {\"id\": id, \"ok\": True}",
        &owners,
        &tests,
    );

    assert!(finding.is_none_or(|finding| {
        !finding.evidence.iter().any(|entry| {
            entry == "related_test_relation: api_client_route_call (test_item_rejects_text_id)"
        })
    }));
    Ok(())
}

#[test]
fn classify_change_uses_status_discriminator_for_route_response_constructor_assignment()
-> Result<(), String> {
    let source = r#"
class Response:
    def __init__(self, status_code, detail):
        self.status_code = status_code
        self.detail = detail

api = object()

@api.post("/checkout")
def checkout(payload):
    if payload.get("expired"):
        response = Response(status_code=422, detail="coupon expired")
        return response
    return Response(status_code=200, detail="ok")
"#;
    let owners = extract_owners(Path::new("app/checkout.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_checkout.py"),
        r#"
from starlette.testclient import TestClient
from app.checkout import api

def test_expired_coupon_response_smoke():
    client = TestClient(api)
    response = client.post("/checkout", json={"expired": True})
    assert response
"#,
    );

    let Some(finding) = classify_change(
        Path::new("app/checkout.py"),
        12,
        "        response = Response(status_code=422, detail=\"coupon expired\")",
        &owners,
        &tests,
    ) else {
        return Err("changed route response constructor should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.probe.family, ProbeFamily::FieldConstruction);
    assert_eq!(
        finding
            .activation
            .missing_discriminators
            .first()
            .map(|missing| missing.value.as_str()),
        Some("response.status_code == 422")
    );
    assert!(finding.evidence.iter().any(|entry| entry
        == "related_test_relation: api_client_route_call (test_expired_coupon_response_smoke)"));
    Ok(())
}

#[test]
fn classify_change_dynamic_route_registration_fails_closed() -> Result<(), String> {
    let source = r#"
api = object()

def route_path():
    return "/checkout"

@api.post(route_path())
def checkout(payload):
    if payload.get("expired"):
        return {"detail": "coupon expired"}
    return {"detail": "ok"}
"#;
    let owners = extract_owners(Path::new("app/checkout.py"), source);
    let tests = extract_tests(
        Path::new("tests/test_checkout.py"),
        r#"
from starlette.testclient import TestClient
from app.checkout import api

def test_expired_coupon_response_smoke():
    client = TestClient(api)
    response = client.post("/checkout", json={"expired": True})
    assert response
"#,
    );

    let Some(finding) = classify_change(
        Path::new("app/checkout.py"),
        10,
        "        return {\"detail\": \"coupon expired\"}",
        &owners,
        &tests,
    ) else {
        return Err("changed dynamic route return inside owner should classify".to_string());
    };

    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::DecoratorIndirection)
    );
    assert!(finding.canonical_gap.is_none());
    assert!(finding.activation.missing_discriminators.is_empty());
    assert!(
        finding
            .missing
            .iter()
            .any(|entry| entry.contains("dynamic_route_registration")),
        "expected dynamic-route limitation in {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn cli_decorators_are_transparent_only_for_static_cli_shapes() -> Result<(), String> {
    for decorator in [
        "click.command",
        "click.group",
        "click.option",
        "click.argument",
        "typer.command",
        "typer.callback",
    ] {
        assert!(
            is_transparent_owner_decorator(decorator),
            "expected CLI decorator `{decorator}` to be transparent"
        );
    }

    let typer_owners = extract_owners(
        Path::new("src/commands.py"),
        "import typer\n\napp = typer.Typer()\n\n@app.command()\ndef ship():\n    print(\"sent\")\n",
    );
    let typer_owner = typer_owners
        .iter()
        .find(|owner| owner.name == "ship")
        .ok_or_else(|| "expected Typer command owner".to_string())?;
    assert!(
        is_transparent_owner_decorator_for_owner("app.command", typer_owner),
        "Typer app.command should be transparent when a typer import is present"
    );
    assert_eq!(typer_owner.cli_receiver_names, vec!["app".to_string()]);

    let custom_owners = extract_owners(
        Path::new("src/custom.py"),
        "import typer\n\napp = object()\n\n@app.command()\ndef ship():\n    print(\"sent\")\n",
    );
    let custom_owner = custom_owners
        .iter()
        .find(|owner| owner.name == "ship")
        .ok_or_else(|| "expected custom command owner".to_string())?;
    assert!(
        !is_transparent_owner_decorator_for_owner("app.command", custom_owner),
        "custom app.command should remain a decorator-indirection limit"
    );

    Ok(())
}

#[test]
fn cli_output_discriminators_cover_echo_streams_and_exit_codes() {
    assert_eq!(
        python_output_or_call_discriminator("click.echo(\"shipment queued\")").as_deref(),
        Some("output contains \"shipment queued\"")
    );
    assert_eq!(
        python_output_or_call_discriminator("typer.echo(\"shipment queued\")").as_deref(),
        Some("output contains \"shipment queued\"")
    );
    assert_eq!(
        python_output_or_call_discriminator("sys.stdout.write(\"shipment queued\")").as_deref(),
        Some("stdout contains \"shipment queued\"")
    );
    assert_eq!(
        python_output_or_call_discriminator("sys.stderr.write(\"shipment failed\")").as_deref(),
        Some("stderr contains \"shipment failed\"")
    );
    assert_eq!(
        python_output_or_call_discriminator("sys.exit(2)").as_deref(),
        Some("exit_code == 2")
    );
    assert_eq!(
        python_output_or_call_discriminator("raise SystemExit(2)").as_deref(),
        Some("exit_code == 2")
    );
    assert_eq!(python_output_or_call_discriminator("sys.exit(code)"), None);
}

#[test]
fn appended_value_discriminator_names_contents_not_length() {
    assert_eq!(
        python_output_or_call_discriminator("buf.append(msg.upper())").as_deref(),
        Some("buf contents == [<expected value>]")
    );
    assert_eq!(
        python_output_or_call_discriminator("self.buf.append(msg)").as_deref(),
        Some("buf contents == [<expected value>]")
    );
    assert_eq!(python_output_or_call_discriminator("buf.append()"), None);
    // A literal argument keeps the literal-based shapes below it.
    assert_eq!(
        python_output_or_call_discriminator("print(\"queued\")").as_deref(),
        Some("output contains \"queued\"")
    );
    // A literal append keeps its concrete discriminator; the placeholder
    // contents shape applies only when no string literal names the value.
    assert_eq!(
        python_output_or_call_discriminator("buf.append(\"queued\")").as_deref(),
        Some("call includes \"queued\"")
    );
    assert_eq!(
        python_output_or_call_discriminator("buf.append('queued')").as_deref(),
        Some("call includes 'queued'")
    );
    // `.push(` is not a Python list append and names no discriminator.
    assert_eq!(python_output_or_call_discriminator("buf.push(msg)"), None);
}

#[test]
fn extract_tests_records_vararg_and_kwarg_pytest_fixtures() -> Result<(), String> {
    let tests = extract_tests(
        Path::new("tests/test_fixtures.py"),
        r#"
def test_fixture_args(amount, *extras, client, **kw):
    assert amount == 1
"#,
    );
    let test = tests
        .first()
        .ok_or_else(|| "expected pytest test to be extracted".to_string())?;
    assert_eq!(
        test.fixtures,
        vec![
            "amount".to_string(),
            "client".to_string(),
            "extras".to_string(),
            "kw".to_string(),
        ]
    );
    Ok(())
}

#[test]
fn verify_command_for_test_selects_pytest_and_unittest_runners() -> Result<(), String> {
    let tests = extract_tests(
        Path::new("tests/test_checkout.py"),
        r#"
import unittest

class TestCheckout:
    def test_pytest_route(self):
        assert checkout() == "ok"

class CheckoutTests(unittest.TestCase):
    def test_unittest_route(self):
        self.assertEqual(checkout(), "ok")
"#,
    );
    let pytest_test = tests
        .iter()
        .find(|test| test.name == "test_pytest_route")
        .ok_or_else(|| "missing pytest class test".to_string())?;
    let unittest_test = tests
        .iter()
        .find(|test| test.name == "test_unittest_route")
        .ok_or_else(|| "missing unittest class test".to_string())?;

    assert_eq!(pytest_test.qualified_name, "TestCheckout.test_pytest_route");
    assert_eq!(
        verify_command_for_test_on(pytest_test, false).as_deref(),
        Some("python -m pytest tests/test_checkout.py::TestCheckout::test_pytest_route")
    );
    assert_eq!(
        unittest_test.qualified_name,
        "CheckoutTests.test_unittest_route"
    );
    assert_eq!(
        verify_command_for_test_on(unittest_test, false).as_deref(),
        Some("python -m unittest tests.test_checkout.CheckoutTests.test_unittest_route")
    );
    Ok(())
}

#[test]
fn verify_command_quotes_shell_metacharacters_and_leaves_plain_paths_raw() -> Result<(), String> {
    let pytest_source = "def test_ok():\n    assert True\n";
    let unittest_source = "import unittest\n\nclass T(unittest.TestCase):\n    def test_ok(self):\n        self.assertTrue(True)\n";
    let hostile = extract_tests(Path::new("tests/foo$(id).py"), pytest_source);
    let hostile_test = hostile
        .iter()
        .find(|test| test.name == "test_ok")
        .ok_or_else(|| "missing hostile pytest".to_string())?;
    assert_eq!(
        verify_command_for_test_on(hostile_test, false).as_deref(),
        Some("python -m pytest 'tests/foo$(id).py'::test_ok")
    );
    let placement = python_repair_placement_on(
        &ExposureClass::WeaklyExposed,
        &[PythonRelatedCandidate {
            test: hostile_test,
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        }],
        None,
        false,
    )
    .ok_or_else(|| "weak pytest relation should still place a repair".to_string())?;
    assert_eq!(
        placement.suggested_test_file, "tests/foo$(id).py",
        "the stored test path stays the raw spelling"
    );
    assert_eq!(
        placement.suggested_test_node_id.as_deref(),
        Some("tests/foo$(id).py::test_ok"),
        "the stored node id is not a shell token"
    );
    assert_eq!(
        placement.verify_command,
        "python -m pytest 'tests/foo$(id).py'::test_ok"
    );

    let spaced = extract_tests(Path::new("tests/my file.py"), pytest_source);
    let spaced_test = spaced
        .iter()
        .find(|test| test.name == "test_ok")
        .ok_or_else(|| "missing spaced pytest".to_string())?;
    assert_eq!(
        verify_command_for_test_on(spaced_test, false).as_deref(),
        Some("python -m pytest 'tests/my file.py'::test_ok")
    );

    let quoted = extract_tests(Path::new("tests/o'brien.py"), pytest_source);
    let quoted_test = quoted
        .iter()
        .find(|test| test.name == "test_ok")
        .ok_or_else(|| "missing quoted pytest".to_string())?;
    assert_eq!(
        verify_command_for_test_on(quoted_test, false).as_deref(),
        Some("python -m pytest 'tests/o'\\''brien.py'::test_ok")
    );

    let plain = extract_tests(Path::new("tests/test_checkout.py"), pytest_source);
    let plain_test = plain
        .iter()
        .find(|test| test.name == "test_ok")
        .ok_or_else(|| "missing plain pytest".to_string())?;
    assert_eq!(
        verify_command_for_test_on(plain_test, false).as_deref(),
        Some("python -m pytest tests/test_checkout.py::test_ok"),
        "a plain relative path must stay unquoted"
    );

    let hostile_unit = extract_tests(Path::new("tests/foo$(id).py"), unittest_source);
    let hostile_unit_test = hostile_unit
        .iter()
        .find(|test| test.name == "test_ok")
        .ok_or_else(|| "missing hostile unittest".to_string())?;
    assert_eq!(
        verify_command_for_test_on(hostile_unit_test, false).as_deref(),
        Some("python -m unittest 'tests.foo$(id)'.T.test_ok")
    );
    let unit_placement = python_repair_placement_on(
        &ExposureClass::WeaklyExposed,
        &[PythonRelatedCandidate {
            test: hostile_unit_test,
            relation: PythonRelationKind::SyntacticCall,
            forwarder: None,
        }],
        None,
        false,
    )
    .ok_or_else(|| "weak unittest relation should still place a repair".to_string())?;
    assert_eq!(unit_placement.suggested_test_node_id, None);
    assert_eq!(
        unit_placement.verify_command,
        "python -m unittest 'tests.foo$(id)'.T.test_ok"
    );
    Ok(())
}

#[test]
fn excinfo_value_field_read_uses_exception_assertion_shape() -> Result<(), String> {
    let source = r#"
import pytest

from src.app import parse


def test_parse_error():
    with pytest.raises(ValueError) as excinfo:
        parse("")
    assert excinfo.value.args[0] == "empty"
"#;
    let shapes: BTreeSet<_> = assertion_shapes(source).into_iter().collect();
    if !shapes.contains(&PythonOracleShape::ExceptionAssertion)
        || shapes.contains(&PythonOracleShape::FieldAssertion)
    {
        return Err(format!(
            "excinfo.value assertion must be exception-shaped, not field-shaped: {:?}",
            shapes
        ));
    }
    Ok(())
}

#[test]
fn mixed_return_and_excinfo_compare_stays_non_exception_shaped() -> Result<(), String> {
    let source = r#"
import pytest

from src.app import scale


def test_mixed():
    with pytest.raises(ValueError) as excinfo:
        scale(-1)
    assert scale(2) == excinfo.value.args[0]
"#;
    let tests = extract_tests(Path::new("tests/test_inline.py"), source);
    let mixed = tests
        .iter()
        .flat_map(|test| test.assertions.iter())
        .find(|assertion| assertion.text.contains("scale(2)"))
        .ok_or_else(|| "missing mixed compare assertion".to_string())?;
    if mixed.oracle_shape == PythonOracleShape::ExceptionAssertion {
        return Err(format!(
            "mixed return/excinfo compare must not be exception-only shaped: {:?}",
            mixed.oracle_shape
        ));
    }
    Ok(())
}

#[test]
fn unittest_oracle_shapes_use_assertion_arguments() -> Result<(), String> {
    let source = r#"
import unittest

class ResponseTests(unittest.TestCase):
    def test_shapes(self):
        self.assertEqual(response.status_code, 422)
        self.assertDictEqual(payload, {"status": "paid"})
        self.assertIn("expired", result.output)
        self.assertRegex(result.stderr, "expired")
"#;
    let shapes: BTreeSet<_> = assertion_shapes(source).into_iter().collect();
    for expected in [
        PythonOracleShape::StatusCodeAssertion,
        PythonOracleShape::FieldAssertion,
        PythonOracleShape::OutputAssertion,
    ] {
        if !shapes.contains(&expected) {
            return Err(format!(
                "expected unittest oracle shape `{}` in {:?}",
                expected.as_str(),
                shapes
            ));
        }
    }
    Ok(())
}

#[test]
fn oracle_for_call_recognizes_all_unittest_and_mock_variants() -> Result<(), String> {
    let source = r#"
import unittest

class CaseAll(unittest.TestCase):
    def test_variants(self):
        self.assertEqual(actual, 1)
        self.assertNotEqual(actual, 2)
        self.assertTrue(actual)
        self.assertFalse(actual)
        with self.assertRaises(ValueError):
            do_one()
        with self.assertRaisesRegex(ValueError, "bad"):
            do_two()
        self.assertIn("status", payload)
        self.assertRegex(message, "paid")
        self.assertDictEqual(payload, {"status": "paid"})
        mock.assert_called()
        mock.assert_called_once()
        mock.assert_called_with(1)
        mock.assert_called_once_with(1)
        mock.assert_any_call(1)
        mock.assert_has_calls([call(1)])
        mock.assert_not_called()
        unknown_call(actual)
"#;
    let oracles = assertion_oracles(source);
    let strong = oracles
        .iter()
        .filter(|(kind, _)| matches!(kind, OracleKind::ExactValue))
        .count();
    let relational = oracles
        .iter()
        .filter(|(kind, _)| matches!(kind, OracleKind::RelationalCheck))
        .count();
    let smoke = oracles
        .iter()
        .filter(|(kind, _)| matches!(kind, OracleKind::SmokeOnly))
        .count();
    let broad_error = oracles
        .iter()
        .filter(|(kind, _)| matches!(kind, OracleKind::BroadError))
        .count();
    let exact_error = oracles
        .iter()
        .filter(|(kind, _)| matches!(kind, OracleKind::ExactErrorVariant))
        .count();
    let mock_expectations = oracles
        .iter()
        .filter(|(kind, _)| matches!(kind, OracleKind::MockExpectation))
        .count();
    if strong < 2 {
        return Err(format!(
            "expected exact-value oracles (assertEqual/assertDictEqual), got {:?}",
            oracles
        ));
    }
    if relational < 3 {
        return Err(format!(
            "expected relational oracles (assertNotEqual/assertIn/assertRegex), got {:?}",
            oracles
        ));
    }
    if smoke < 2 {
        return Err(format!(
            "expected assertTrue + assertFalse smoke-only oracles, got {:?}",
            oracles
        ));
    }
    if broad_error < 1 {
        return Err(format!(
            "expected assertRaises broad-error oracle, got {:?}",
            oracles
        ));
    }
    if exact_error < 1 {
        return Err(format!(
            "expected assertRaisesRegex exact-error oracle, got {:?}",
            oracles
        ));
    }
    if mock_expectations < 7 {
        return Err(format!(
            "expected seven mock expectation oracles, got {} (oracles: {:?})",
            mock_expectations, oracles
        ));
    }
    Ok(())
}

#[test]
fn oracle_for_call_recognizes_async_mock_expectations() -> Result<(), String> {
    for method in [
        "assert_awaited",
        "assert_awaited_once",
        "assert_awaited_with",
        "assert_awaited_once_with",
    ] {
        let source = format!(
            r#"
from unittest.mock import AsyncMock

async def test_on_parse():
    m = AsyncMock()
    await on_parse("1", m)
    m.{method}(1)
"#
        );
        let oracles = assertion_oracles(&source);
        let mock = oracles
            .iter()
            .filter(|(kind, _)| matches!(kind, OracleKind::MockExpectation))
            .count();
        if mock != 1 {
            return Err(format!(
                "expected one mock_expectation oracle for {method}, got {mock} ({oracles:?})"
            ));
        }
        let unknown = oracles
            .iter()
            .filter(|(kind, _)| matches!(kind, OracleKind::Unknown))
            .count();
        if unknown != 0 {
            return Err(format!(
                "{method} must not read as unknown custom helper ({oracles:?})"
            ));
        }
    }
    Ok(())
}

#[test]
fn oracle_for_assert_expr_falls_back_to_smoke_for_bare_name() -> Result<(), String> {
    let source = r#"
def test_bare_truthy():
    assert flag
"#;
    let oracles = assertion_oracles(source);
    let bare = oracles
        .first()
        .ok_or_else(|| "expected one assertion".to_string())?;
    if bare.0 != OracleKind::SmokeOnly || bare.1 != OracleStrength::Smoke {
        return Err(format!(
            "bare-name assertion should be SmokeOnly/Smoke, got {:?}",
            bare
        ));
    }
    Ok(())
}

#[test]
fn classify_probe_shape_covers_all_python_branches() {
    let predicate_cases = [
        "    elif amount > 0:",
        "    while remaining:",
        "    for entry in items:",
        "    match command:",
        "    case Cmd.Pay():",
    ];
    for line in predicate_cases {
        let (family, delta) = classify_probe_shape(line);
        assert_eq!(family, ProbeFamily::Predicate, "predicate for `{line}`");
        assert_eq!(delta, DeltaKind::Control, "predicate delta for `{line}`");
    }
    let error_cases = [
        "    raise",
        "    try:",
        "    except* RuntimeError:",
        "    finally:",
        "    with pytest.raises(ValueError):",
    ];
    for line in error_cases {
        let (family, delta) = classify_probe_shape(line);
        assert_eq!(family, ProbeFamily::ErrorPath, "error path for `{line}`");
        assert_eq!(delta, DeltaKind::Control, "error delta for `{line}`");
    }
    let (family, delta) = classify_probe_shape("    return");
    assert_eq!(family, ProbeFamily::ReturnValue);
    assert_eq!(delta, DeltaKind::Value);

    // assign whose RHS looks like a call -> side effect via Effect.
    let (family, delta) = classify_probe_shape("    handle = service.handler()");
    assert_eq!(family, ProbeFamily::SideEffect);
    assert_eq!(delta, DeltaKind::Effect);

    // `await call()` should classify as SideEffect via the await-strip
    // branch in `classify_probe_shape`.
    let (family, delta) = classify_probe_shape("    await pump.push(event)");
    assert_eq!(family, ProbeFamily::SideEffect);
    assert_eq!(delta, DeltaKind::Effect);

    // Plain string-only line falls into the conservative predicate default.
    let (family, delta) = classify_probe_shape("    \"docstring\"");
    assert_eq!(family, ProbeFamily::Predicate);
    assert_eq!(delta, DeltaKind::Control);

    // Mock initializer assignment ends with `)` and contains `Mock(`,
    // so it must take the SideEffect/Effect branch before the call
    // fallthrough.
    let (family, delta) = classify_probe_shape("    callback = Mock(name=\"sent\")");
    assert_eq!(family, ProbeFamily::SideEffect);
    assert_eq!(delta, DeltaKind::Effect);
}

#[test]
fn body_calls_owner_filters_comments_and_string_mentions() {
    let owner = PythonOwner {
        name: "apply_discount".to_string(),
        qualified_name: "apply_discount".to_string(),
        file: PathBuf::from("src/pricing.py"),
        start_line: 1,
        end_line: 5,
        owner_kind: Some(OwnerKind::Function),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };

    let comment_only = "    # apply_discount(100)\n    other()\n";
    assert!(
        !body_calls_owner(comment_only, &owner),
        "matches on commented-out call sites should be filtered"
    );

    let inside_string = "    note = \"call apply_discount(\"\n    other()\n";
    assert!(
        !body_calls_owner(inside_string, &owner),
        "matches inside an open string should be filtered"
    );

    let identifier_prefix = "    not_apply_discount(1)\n";
    assert!(
        !body_calls_owner(identifier_prefix, &owner),
        "identifier-prefixed names should not match call boundary"
    );

    let real = "    result = apply_discount(100)\n";
    assert!(
        body_calls_owner(real, &owner),
        "real top-level call should match"
    );
}

#[test]
fn body_calls_owner_reaches_nested_function_through_enclosing_call() -> Result<(), String> {
    let owners = extract_owners(
        std::path::Path::new("hostile/nested.py"),
        "def label(n):\n    def inner(m):\n        return f'#{m}'\n    return inner(n)\n",
    );
    let nested = owners
        .iter()
        .find(|owner| owner.qualified_name == "label.inner")
        .ok_or_else(|| "nested owner missing".to_string())?;
    assert!(
        body_calls_owner("    assert label(3) == '#3'\n", nested),
        "a test calling the enclosing function reaches its nested function"
    );
    assert!(
        !body_calls_owner("    assert other(3) == '#3'\n", nested),
        "a test calling an unrelated function does not reach the nested function"
    );
    Ok(())
}

#[test]
fn body_calls_owner_refuses_nested_function_the_enclosing_body_never_calls() -> Result<(), String> {
    let owners = extract_owners(
        std::path::Path::new("hostile/nested_uncalled.py"),
        "def outer():\n    def inner():\n        return 3\n    return 2\n",
    );
    let nested = owners
        .iter()
        .find(|owner| owner.qualified_name == "outer.inner")
        .ok_or_else(|| "nested owner missing".to_string())?;
    assert!(
        !body_calls_owner("    assert outer() == 2\n", nested),
        "a test calling an enclosing function that never calls the nested def does not reach it"
    );
    let owners = extract_owners(
        std::path::Path::new("hostile/nested_sibling.py"),
        "def outer():\n    def inner():\n        return 3\n    def unused():\n        return inner()\n    return 2\n",
    );
    let nested = owners
        .iter()
        .find(|owner| owner.qualified_name == "outer.inner")
        .ok_or_else(|| "nested owner missing".to_string())?;
    assert!(
        !body_calls_owner("    assert outer() == 2\n", nested),
        "a call from an unused sibling def is not an edge from the enclosing function"
    );
    let owners = extract_owners(
        std::path::Path::new("hostile/nested_rebound.py"),
        "def outer():\n    def inner():\n        return 3\n    inner = lambda: 2\n    return inner()\n",
    );
    let nested = owners
        .iter()
        .find(|owner| owner.qualified_name == "outer.inner")
        .ok_or_else(|| "nested owner missing".to_string())?;
    assert!(
        !body_calls_owner("    assert outer() == 2\n", nested),
        "a rebound nested name may call a different binding, so it gives no reach"
    );
    Ok(())
}

#[test]
fn has_unclosed_quote_handles_escapes_and_nested_quotes() {
    assert!(!has_unclosed_quote("\"closed\""));
    assert!(!has_unclosed_quote("'closed'"));
    assert!(has_unclosed_quote("\"open"));
    assert!(has_unclosed_quote("'open"));
    // Escape sequence inside a string keeps it closed.
    assert!(!has_unclosed_quote("\"escape \\\" here\""));
    // A double-quote inside a single-quoted string does not toggle.
    assert!(has_unclosed_quote("'still \"open"));
    // A backslash followed by nothing is consumed without panic.
    assert!(!has_unclosed_quote("\\"));
}

#[test]
fn contains_any_attribute_call_matches_arbitrary_receiver() {
    assert!(contains_any_attribute_call(
        "    order.apply_discount(100)\n",
        "apply_discount"
    ));
    assert!(!contains_any_attribute_call(
        "    # order.apply_discount(100)\n",
        "apply_discount"
    ));
}

#[test]
fn is_test_file_recognizes_file_and_directory_conventions() {
    assert!(is_test_file(Path::new("tests/foo.py")));
    assert!(is_test_file(Path::new("test/foo.py")));
    assert!(is_test_file(Path::new("src/test_thing.py")));
    assert!(is_test_file(Path::new("src/thing_test.py")));
    assert!(is_test_file(Path::new("nested/tests/sub/utility.py")));
    assert!(is_test_file(Path::new("blog/tests.py")));
    assert!(is_test_file(Path::new("tests.py")));
    assert!(is_test_file(Path::new("blog/test.py")));
    assert!(!is_test_file(Path::new("src/pricing.py")));
    assert!(!is_test_file(Path::new("src/testing.py")));
}

#[test]
fn is_unittest_class_accepts_bare_and_dotted_test_case_bases() -> Result<(), String> {
    let bare = extract_tests(
        Path::new("tests/test_bare.py"),
        "import unittest\nclass A(TestCase):\n    def test_a(self):\n        pass\n",
    );
    let dotted = extract_tests(
        Path::new("tests/test_dotted.py"),
        "import unittest\nclass B(unittest.TestCase):\n    def test_b(self):\n        pass\n",
    );
    let neither = extract_tests(
        Path::new("tests/test_neither.py"),
        "class C(object):\n    def test_c(self):\n        pass\n",
    );
    if bare.first().map(|t| t.framework) != Some(PythonFramework::Unittest) {
        return Err("bare `TestCase` base should mark unittest framework".to_string());
    }
    if dotted.first().map(|t| t.framework) != Some(PythonFramework::Unittest) {
        return Err("`unittest.TestCase` base should mark unittest framework".to_string());
    }
    if !neither.is_empty() {
        return Err("non-TestCase, non-Test* class should not be a pytest class".to_string());
    }
    Ok(())
}

/// #17441: Django's test case classes are `unittest.TestCase` subclasses that
/// Django's runner and plain unittest collect; a project base whose name only
/// ends with one is not one of them.
#[test]
fn is_unittest_class_accepts_django_test_case_bases() -> Result<(), String> {
    for (file, source) in [
        (
            "tests/test_simple.py",
            "from django.test import SimpleTestCase\nclass A(SimpleTestCase):\n    def test_a(self):\n        pass\n",
        ),
        (
            "tests/test_dotted.py",
            "import django.test\nclass B(django.test.TransactionTestCase):\n    def test_b(self):\n        pass\n",
        ),
        (
            "tests/test_live.py",
            "from django.test import LiveServerTestCase\nclass C(LiveServerTestCase):\n    def test_c(self):\n        pass\n",
        ),
        (
            "tests/test_static.py",
            "from django.contrib.staticfiles.testing import StaticLiveServerTestCase\nclass D(StaticLiveServerTestCase):\n    def test_d(self):\n        pass\n",
        ),
    ] {
        let tests = extract_tests(Path::new(file), source);
        if tests.first().map(|t| t.framework) != Some(PythonFramework::Unittest) {
            return Err(format!(
                "{file}: a Django test case base should mark unittest"
            ));
        }
    }
    let lookalike = extract_tests(
        Path::new("tests/test_lookalike.py"),
        "from helpers import MySimpleTestCase\nclass E(MySimpleTestCase):\n    def test_e(self):\n        pass\n",
    );
    if lookalike
        .iter()
        .any(|t| t.framework == PythonFramework::Unittest)
    {
        return Err("`MySimpleTestCase` must not read as a unittest base".to_string());
    }
    Ok(())
}

#[test]
fn is_unittest_class_accepts_isolated_asyncio_test_case_bases_only_by_name() -> Result<(), String> {
    for (file, source) in [
        (
            "tests/test_async_dotted.py",
            "import unittest\nclass A(unittest.IsolatedAsyncioTestCase):\n    async def test_a(self):\n        pass\n",
        ),
        (
            "tests/test_async_bare.py",
            "from unittest import IsolatedAsyncioTestCase\nclass B(IsolatedAsyncioTestCase):\n    def test_b(self):\n        pass\n",
        ),
    ] {
        let tests = extract_tests(Path::new(file), source);
        if tests.first().map(|t| t.framework) != Some(PythonFramework::Unittest) {
            return Err(format!(
                "{file}: IsolatedAsyncioTestCase base should mark unittest"
            ));
        }
    }
    // A project base whose name merely ends with the stdlib name is not it.
    let lookalike = extract_tests(
        Path::new("tests/test_lookalike.py"),
        "from helpers import MyIsolatedAsyncioTestCase\nclass C(MyIsolatedAsyncioTestCase):\n    async def test_c(self):\n        pass\n",
    );
    if lookalike
        .iter()
        .any(|t| t.framework == PythonFramework::Unittest)
    {
        return Err("`MyIsolatedAsyncioTestCase` must not read as a unittest base".to_string());
    }
    Ok(())
}

#[test]
fn normalized_path_strips_dot_slash_prefix_and_normalizes_separators() {
    assert_eq!(normalized_path(Path::new("./src/foo.py")), "src/foo.py");
    assert_eq!(normalized_path(Path::new("src/foo.py")), "src/foo.py");
    // Forward slashes pass through.
    assert_eq!(
        normalized_path(Path::new("crates/ripr/src/lib.py")),
        "crates/ripr/src/lib.py"
    );
}

#[test]
fn text_for_range_clamps_out_of_bounds_offsets() {
    use rustpython_parser::text_size::{TextRange, TextSize};
    let source = "abc";
    let huge = TextRange::new(TextSize::from(10_u32), TextSize::from(99_u32));
    assert_eq!(text_for_range(source, huge), "");
    let partial = TextRange::new(TextSize::from(0_u32), TextSize::from(99_u32));
    assert_eq!(text_for_range(source, partial), "abc");
}

/// The pre-#4495 per-call scan, kept here only as the equivalence oracle
/// for the line-start index in `SourceText`.
fn reference_line_for_offset(source: &str, offset: usize) -> usize {
    let mut line: usize = 1;
    for (idx, ch) in source.char_indices() {
        if idx >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
        }
    }
    line
}

#[test]
fn line_for_offset_counts_newlines() {
    let source = SourceText::new("alpha\nbeta\ngamma");
    // Offset 0 is line 1.
    assert_eq!(source.line_for_offset(0), 1);
    // Offset exactly on the newline stops before counting that newline.
    assert_eq!(source.line_for_offset(5), 1);
    // Offset immediately after the newline counts the next segment as line 2.
    assert_eq!(source.line_for_offset(6), 2);
    // Offset on the second segment is line 2.
    assert_eq!(source.line_for_offset(7), 2);
    // Offset past end stops at the last counted line.
    assert_eq!(source.line_for_offset(999), 3);
}

#[test]
fn line_index_matches_reference_scan_on_edge_case_sources() {
    use rustpython_parser::text_size::{TextRange, TextSize};
    // Deterministic pseudo-random sources over newline, CR and multibyte
    // characters, on top of the named edge cases.
    let alphabet = ['a', '\n', '\r', ' ', '\u{e9}', '\u{20ac}', '\u{1f600}'];
    let mut state: u64 = 0x5eed_1234_abcd_0001;
    let mut generated = Vec::new();
    for len in [1_usize, 2, 7, 31, 200] {
        let mut text = String::new();
        for _ in 0..len {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let pick = usize::try_from(state >> 33).unwrap_or_default() % alphabet.len();
            text.push(alphabet[pick]);
        }
        generated.push(text);
    }
    let named = [
        "",
        "x",
        "\n",
        "\n\n\n",
        "alpha\nbeta\ngamma",
        "no trailing newline",
        "trailing newline\n",
        "crlf\r\nlines\r\n",
        "\r\n\r\n",
        "lone\rcarriage\rreturns",
        "\u{e9}\n\u{fc}\u{20ac}\n\u{1f600}x\r\n",
        "\u{1f600}\u{1f600}\n\u{1f600}",
    ];
    let mut compared = 0_usize;
    let mut non_boundary = 0_usize;
    for text in named
        .iter()
        .copied()
        .chain(generated.iter().map(String::as_str))
    {
        let source = SourceText::new(text);
        // Every offset through the end, past the end, and far past the end.
        let offsets = (0..=text.len() + 3).chain([usize::MAX]);
        for offset in offsets {
            if offset < text.len() && !text.is_char_boundary(offset) {
                non_boundary += 1;
            }
            assert_eq!(
                source.line_for_offset(offset),
                reference_line_for_offset(text, offset),
                "offset {offset} in {text:?}"
            );
            compared += 1;
        }
        // The offset equal to the file length is the module owner's end.
        let end = u32::try_from(text.len()).unwrap_or(u32::MAX);
        let whole = TextRange::new(TextSize::from(0), TextSize::from(end));
        assert_eq!(
            line_for_range_start(&source, whole),
            reference_line_for_offset(text, 0)
        );
        assert_eq!(
            line_for_range_end(&source, whole),
            reference_line_for_offset(text, text.len())
        );
    }
    // The corpus really exercised multibyte interiors, not only boundaries.
    assert!(non_boundary > 20, "non-boundary offsets: {non_boundary}");
    assert!(compared > 500, "compared offsets: {compared}");
}

/// Four lines per function; each function yields owner and statement facts.
fn generated_large_python_module(functions: usize) -> String {
    let mut text = String::new();
    for index in 0..functions {
        text.push_str(&format!(
            "def f{index}(x):\n    if x > {index}:\n        return x + {index}\n    return x - 1\n"
        ));
    }
    text
}

#[test]
fn source_fact_extraction_stays_linear_on_a_large_module() {
    // In a debug build the per-lookup rescan took about 249s at 20k lines
    // (quadratic: 15s at 5k lines, 62s at 10k) and the indexed path about
    // 1.3s (#4495). Compare 2,500 with 5,000 functions on the same runner
    // instead of bounding seconds, so runner speed cancels out.
    crate::testing::scale::Retry::Paired.assert_growth_within(
        "python extraction",
        2_500,
        5_000,
        3,
        |functions| {
            let source = generated_large_python_module(functions);
            assert_eq!(source.lines().count(), 4 * functions);
            let facts = extract_source_facts(Path::new("src/large.py"), &source);
            // The fixture parsed and produced per-function facts with late lines.
            assert!(facts.limitations.is_empty(), "{:?}", facts.limitations);
            assert_eq!(
                facts
                    .owners
                    .iter()
                    .filter(|owner| !owner.is_module_owner())
                    .count(),
                functions
            );
            let last_name = format!("f{}", functions - 1);
            let last_owner = facts.owners.iter().find(|owner| owner.name == last_name);
            assert_eq!(
                last_owner.map(|owner| owner.start_line),
                Some(4 * functions - 3)
            );
            assert_eq!(
                last_owner.and_then(|owner| owner.term_facts.first_mention_line("x")),
                Some(4 * functions - 2)
            );
            assert!(
                facts.facts.len() > functions * 4,
                "facts: {}",
                facts.facts.len()
            );
        },
    );
}

/// Per-file scans that every owner or every constant used to repeat stay
/// linear: the Typer receiver scan (once per owner) and the walrus-binding
/// scan (once per module constant) each ran over the whole source.
#[test]
fn typer_receivers_and_constant_walrus_checks_stay_linear() {
    crate::testing::scale::assert_growth_within(
        "typer and constant scans",
        2_500,
        5_000,
        3,
        |functions| {
            let mut typer = String::from("import typer\napp = typer.Typer()\n");
            for index in 0..functions {
                typer.push_str(&format!("def f{index}(x):\n    return x + {index}\n"));
            }
            let constants = 4 * functions;
            let mut constant_module = String::new();
            for index in 0..constants {
                constant_module.push_str(&format!("C{index} = {index}\n"));
            }
            constant_module.push_str(&format!("def f(x):\n    return x + C{}\n", constants - 1));

            let typer_facts = extract_source_facts(Path::new("src/cli.py"), &typer);
            let constant_facts = extract_source_facts(Path::new("src/limits.py"), &constant_module);

            let last_name = format!("f{}", functions - 1);
            let last = typer_facts
                .owners
                .iter()
                .find(|owner| owner.name == last_name)
                .ok_or("last owner");
            assert_eq!(
                last.map(|owner| owner.cli_receiver_names.clone()),
                Ok(vec!["app".to_string()])
            );
            let owner = constant_facts
                .owners
                .iter()
                .find(|owner| owner.name == "f")
                .ok_or("f owner");
            assert_eq!(
                owner.map(|owner| owner.module_constants.len()),
                Ok(constants)
            );
        },
    );
}

#[test]
fn looks_like_call_expression_handles_trailing_semicolons_and_whitespace() {
    assert!(looks_like_call_expression("notify(event);"));
    assert!(looks_like_call_expression("notify(event)   "));
    assert!(!looks_like_call_expression("notify"));
    assert!(!looks_like_call_expression("notify("));
}

#[test]
fn contains_mock_initializer_recognizes_both_constructors() {
    assert!(contains_mock_initializer("callback = Mock(name='x')"));
    assert!(contains_mock_initializer("callback = MagicMock(name='y')"));
    assert!(!contains_mock_initializer("notify(payload)"));
}

#[test]
fn is_known_mock_constructor_import_matches_imported_and_aliased() {
    let imported = PythonImport {
        imported: "Mock".to_string(),
        alias: "Mock".to_string(),
        source_module: String::new(),
    };
    let aliased = PythonImport {
        imported: "MagicMock".to_string(),
        alias: "MM".to_string(),
        source_module: String::new(),
    };
    let alias_only = PythonImport {
        imported: "Other".to_string(),
        alias: "Mock".to_string(),
        source_module: String::new(),
    };
    let unrelated = PythonImport {
        imported: "json".to_string(),
        alias: "json".to_string(),
        source_module: String::new(),
    };
    assert!(is_known_mock_constructor_import(&imported));
    assert!(is_known_mock_constructor_import(&aliased));
    assert!(is_known_mock_constructor_import(&alias_only));
    assert!(!is_known_mock_constructor_import(&unrelated));
}

#[test]
fn static_limit_detects_monkeypatch_setitem_and_delattr() -> Result<(), String> {
    let owner = extract_owners(Path::new("src/service.py"), "def total():\n    return 1\n")
        .into_iter()
        .next()
        .ok_or_else(|| "missing owner".to_string())?;
    let setitem_tests = extract_tests(
        Path::new("tests/test_setitem.py"),
        "from src.service import total\n\ndef test_total(monkeypatch):\n    monkeypatch.setitem({}, \"key\", lambda: 1)\n    assert total() == 1\n",
    );
    let delattr_tests = extract_tests(
        Path::new("tests/test_delattr.py"),
        "from src.service import total\n\ndef test_total(monkeypatch):\n    monkeypatch.delattr(\"src.service.helper\")\n    assert total() == 1\n",
    );
    let setitem_candidates = related_test_candidates(&owner, &setitem_tests);
    let delattr_candidates = related_test_candidates(&owner, &delattr_tests);
    let setitem = static_limit_for_change("    return total()", &owner, &setitem_candidates)
        .ok_or_else(|| "expected MockedModule for monkeypatch.setitem".to_string())?;
    let delattr = static_limit_for_change("    return total()", &owner, &delattr_candidates)
        .ok_or_else(|| "expected MockedModule for monkeypatch.delattr".to_string())?;
    if setitem.kind != StaticLimitKind::MockedModule {
        return Err(format!(
            "expected MockedModule for monkeypatch.setitem, got {:?}",
            setitem.kind
        ));
    }
    if delattr.kind != StaticLimitKind::MockedModule {
        return Err(format!(
            "expected MockedModule for monkeypatch.delattr, got {:?}",
            delattr.kind
        ));
    }
    Ok(())
}

#[test]
fn static_limit_returns_none_when_no_limits_apply() -> Result<(), String> {
    let owner = extract_owners(Path::new("src/service.py"), "def total():\n    return 1\n")
        .into_iter()
        .next()
        .ok_or_else(|| "missing owner".to_string())?;
    assert!(
        static_limit_for_change("    return 1", &owner, &[]).is_none(),
        "plain return without indirection should not raise a static_limit"
    );
    Ok(())
}

#[test]
fn static_limit_picks_first_non_transparent_decorator() -> Result<(), String> {
    // The owner has `@staticmethod` (transparent) followed by a
    // non-transparent decorator. The static-limit picker must skip
    // the transparent one and report the non-transparent one.
    let owner = extract_owners(
            Path::new("src/service.py"),
            "class Service:\n    @staticmethod\n    @retry(times=3)\n    def total():\n        return 1\n",
        )
        .into_iter()
        .next()
        .ok_or_else(|| "missing owner".to_string())?;
    let limit = static_limit_for_change("    return 1", &owner, &[])
        .ok_or_else(|| "expected DecoratorIndirection limit".to_string())?;
    if limit.kind != StaticLimitKind::DecoratorIndirection {
        return Err(format!(
            "expected DecoratorIndirection, got {:?}",
            limit.kind
        ));
    }
    if !limit.evidence.contains("retry") {
        return Err(format!(
            "expected evidence to name the `retry` decorator, got {}",
            limit.evidence
        ));
    }
    Ok(())
}

#[test]
fn decorator_argument_line_belongs_to_the_decorated_function() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/svc.py"),
        "import functools\n\n@retry(3)\n@functools.cache\ndef flaky():\n    return 1\n\nVALUE = 2\n",
    );
    for line in [3, 4, 5] {
        let owner =
            super::workspace::owner_for_changed_line(Path::new("src/svc.py"), line, &owners)
                .ok_or_else(|| format!("no owner for line {line}"))?;
        if owner.name != "flaky" {
            return Err(format!(
                "line {line} owned by `{}`, expected flaky",
                owner.name
            ));
        }
    }
    let after = super::workspace::owner_for_changed_line(Path::new("src/svc.py"), 8, &owners)
        .ok_or_else(|| "no owner for module line".to_string())?;
    if after.name == "flaky" {
        return Err("a line after the function must not belong to it".to_string());
    }
    Ok(())
}

#[test]
fn changed_line_owner_lookup_matches_divergent_spellings_of_the_same_file_only()
-> Result<(), String> {
    let source = "def flaky():\n    return 1\n";
    let owners = extract_owners(Path::new("./src/svc.py"), source);
    let mut other = extract_owners(Path::new("lib/svc.py"), source);
    for owner in &mut other {
        owner.name = "elsewhere".to_string();
    }
    let all: Vec<PythonOwner> = owners.into_iter().chain(other).collect();
    // The same file under each spelling `normalized_path` folds together.
    for spelling in [
        "src/svc.py",
        "./src/svc.py",
        "src\\svc.py",
        "././src/svc.py",
    ] {
        let owner = super::workspace::owner_for_changed_line(Path::new(spelling), 2, &all)
            .ok_or_else(|| format!("no owner for `{spelling}`"))?;
        if owner.name != "flaky" {
            return Err(format!("`{spelling}` resolved to `{}`", owner.name));
        }
    }
    // Same last segment, another directory: never folded together.
    let elsewhere = super::workspace::owner_for_changed_line(Path::new("lib/svc.py"), 2, &all)
        .ok_or_else(|| "no owner for lib/svc.py".to_string())?;
    if elsewhere.name != "elsewhere" {
        return Err(format!("lib/svc.py resolved to `{}`", elsewhere.name));
    }
    for unrelated in ["src/svc2.py", "svc.pyc", "src/other.py"] {
        if super::workspace::owner_for_changed_line(Path::new(unrelated), 2, &all).is_some() {
            return Err(format!("`{unrelated}` must not resolve to an owner"));
        }
    }
    Ok(())
}

#[test]
fn a_files_run_of_owners_gives_every_line_the_same_owner() -> Result<(), String> {
    use super::workspace::{owner_for_changed_line, owners_around};

    let source = "import os\n\n\nclass Box:\n    def get(self):\n        return 1\n\n\ndef free():\n    return 2\n";
    let mut all = Vec::new();
    // `src/svc.py` stands in two spellings with another file between them.
    for file in [
        "a/svc.py",
        "./src/svc.py",
        "src/mid.py",
        "src/svc.py",
        "z/svc.py",
    ] {
        all.extend(extract_owners(Path::new(file), source));
    }
    for file in [
        "a/svc.py",
        "src/svc.py",
        "src\\svc.py",
        "src/mid.py",
        "z/svc.py",
        "src/none.py",
    ] {
        let file = Path::new(file);
        let run = owners_around(file, &all);
        assert!(run.len() < all.len(), "{}", file.display());
        for line in 1..=12 {
            let read_whole = owner_for_changed_line(file, line, &all);
            let read_run = owner_for_changed_line(file, line, run);
            assert_eq!(read_whole.is_some(), read_run.is_some());
            if let Some((whole, found)) = read_whole.zip(read_run) {
                assert!(std::ptr::eq(whole, found), "{} {line}", file.display());
            }
        }
    }
    Ok(())
}

#[test]
fn changed_lines_of_a_file_find_its_owners_once() -> Result<(), String> {
    use super::classify::classify_change_with_value_origins;
    use super::workspace::OWNER_RUN_SCANS;

    let source = "def total(n):\n    low = n + 1\n    high = n + 2\n    return low + high\n";
    let mut owners = extract_owners(Path::new("a.py"), source);
    owners.extend(extract_owners(Path::new("b.py"), source));
    let mut memo = super::related_tests::RelatedCandidateMemo::default();
    let mut origins = crate::value_origins::ValueOrigins::default();
    for (file, scans) in [("b.py", 1), ("a.py", 1), ("b.py", 1)] {
        let before = OWNER_RUN_SCANS.with(std::cell::Cell::get);
        for (line, new, old) in [
            (2, "    low = n + 1", "    low = n + 5"),
            (3, "    high = n + 2", "    high = n + 6"),
            (4, "    return low + high", "    return low - high"),
        ] {
            let finding = classify_change_with_value_origins(
                Path::new(file),
                line,
                new,
                Some(old),
                &owners,
                &[],
                PythonNoBehaviorContext::default(),
                Some(source),
                &mut origins,
                Some(&mut memo),
            )
            .ok_or_else(|| format!("{file} line {line} should classify"))?;
            assert_eq!(finding.probe.location.file, Path::new(file));
        }
        assert_eq!(
            OWNER_RUN_SCANS.with(std::cell::Cell::get) - before,
            scans,
            "{file}"
        );
    }
    Ok(())
}

#[test]
fn decorator_argument_edit_raises_decorator_indirection() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/svc.py"),
        "@retry(3)\ndef flaky():\n    return 1\n",
    );
    let owner = super::workspace::owner_for_changed_line(Path::new("src/svc.py"), 1, &owners)
        .ok_or_else(|| "no owner for decorator line".to_string())?;
    let limit = static_limit_for_change("@retry(3)", owner, &[])
        .ok_or_else(|| "expected DecoratorIndirection limit".to_string())?;
    if limit.kind != StaticLimitKind::DecoratorIndirection {
        return Err(format!(
            "expected DecoratorIndirection, got {:?}",
            limit.kind
        ));
    }
    Ok(())
}

#[test]
fn imported_module_matches_owner_compares_last_segment_to_owner_stem() {
    let owner = PythonOwner {
        name: "apply_discount".to_string(),
        qualified_name: "apply_discount".to_string(),
        file: PathBuf::from("src/pricing.py"),
        start_line: 1,
        end_line: 1,
        owner_kind: Some(OwnerKind::Function),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    let dotted = PythonImport {
        imported: "src.pricing".to_string(),
        alias: "pricing".to_string(),
        source_module: String::new(),
    };
    let plain = PythonImport {
        imported: "pricing".to_string(),
        alias: "pricing".to_string(),
        source_module: String::new(),
    };
    let mismatched = PythonImport {
        imported: "src.tax".to_string(),
        alias: "tax".to_string(),
        source_module: String::new(),
    };
    assert!(imported_module_matches_owner(
        &dotted,
        &owner,
        Path::new("tests/test_x.py")
    ));
    assert!(imported_module_matches_owner(
        &plain,
        &owner,
        Path::new("tests/test_x.py")
    ));
    assert!(!imported_module_matches_owner(
        &mismatched,
        &owner,
        Path::new("tests/test_x.py")
    ));
}

/// #4566: a src-layout short module name two workspace files share
/// identifies the owner only for a test inside the owner's project root.
#[test]
fn shared_src_layout_module_name_identifies_owner_only_from_its_project() -> Result<(), String> {
    let owner_for = |file: &str| PythonOwner {
        name: "price".to_string(),
        qualified_name: "price".to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 4,
        owner_kind: Some(OwnerKind::Function),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    let sources = [
        PathBuf::from("a/src/shared/calc.py"),
        PathBuf::from("b/src/shared/calc.py"),
        PathBuf::from("c/src/only_c/calc.py"),
    ];
    let mut owners = vec![
        owner_for("a/src/shared/calc.py"),
        owner_for("c/src/only_c/calc.py"),
    ];
    super::related_tests::apply_src_module_ambiguity(&mut owners, sources.iter());
    let [shared_owner, unique_owner] = owners.as_slice() else {
        return Err(format!("expected two owners, got {owners:?}"));
    };
    let from = |module: &str| PythonImport {
        imported: "price".to_string(),
        alias: "price".to_string(),
        source_module: module.to_string(),
    };
    let shared = from("shared.calc");
    // The owner's own package test keeps the short name.
    assert!(import_source_module_matches_owner(
        &shared,
        shared_owner,
        Path::new("a/tests/test_calc.py")
    ));
    // The rival package's test imports its own module: no identity.
    assert!(!import_source_module_matches_owner(
        &shared,
        shared_owner,
        Path::new("b/tests/test_calc.py")
    ));
    // A third package cannot tell which one it imports: fail closed.
    assert!(!import_source_module_matches_owner(
        &shared,
        shared_owner,
        Path::new("c/tests/test_calc.py")
    ));
    // The full repository path is never ambiguous.
    assert!(import_source_module_matches_owner(
        &from("a.src.shared.calc"),
        shared_owner,
        Path::new("b/tests/test_calc.py")
    ));
    // A unique short name still identifies the owner from any package, so a
    // sibling-package test keeps its cross-package relation.
    assert!(import_source_module_matches_owner(
        &from("only_c.calc"),
        unique_owner,
        Path::new("a/tests/test_calc.py")
    ));
    assert!(unique_owner.ambiguous_src_modules.is_empty());
    Ok(())
}

/// A root-level src layout and a package-level one: the deeper project owns
/// its tests, the root owns the rest.
#[test]
fn nested_src_layout_rival_claims_tests_under_its_own_root() {
    let owner = |file: &str| PythonOwner {
        name: "price".to_string(),
        qualified_name: "price".to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 4,
        owner_kind: Some(OwnerKind::Function),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    let sources = [
        PathBuf::from("src/shared/calc.py"),
        PathBuf::from("plugins/b/src/shared/calc.py"),
    ];
    let mut owners = vec![owner("src/shared/calc.py")];
    super::related_tests::apply_src_module_ambiguity(&mut owners, sources.iter());
    let import = PythonImport {
        imported: "price".to_string(),
        alias: "price".to_string(),
        source_module: "shared.calc".to_string(),
    };
    assert!(import_source_module_matches_owner(
        &import,
        &owners[0],
        Path::new("tests/test_calc.py")
    ));
    assert!(!import_source_module_matches_owner(
        &import,
        &owners[0],
        Path::new("plugins/b/tests/test_calc.py")
    ));
}

/// #13786: a package that re-exports the owner (`core/__init__.py` importing
/// from `core/impl.py`) is shadowed by a same-project plain `core.py` just as
/// the owner's own src short name is; without that rival it keeps its credit.
#[test]
fn reexport_package_name_with_a_same_project_plain_module_identifies_neither() {
    let owner = PythonOwner {
        name: "price".to_string(),
        qualified_name: "price".to_string(),
        file: PathBuf::from("svc/a/src/core/impl.py"),
        start_line: 1,
        end_line: 4,
        owner_kind: Some(OwnerKind::Function),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: vec!["core".to_string()],
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    let import = PythonImport {
        imported: "price".to_string(),
        alias: "price".to_string(),
        source_module: "core".to_string(),
    };
    let identifies = |sources: &[&str]| {
        let sources = sources.iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut owners = vec![owner.clone()];
        super::related_tests::apply_src_module_ambiguity(&mut owners, sources.iter());
        import_source_module_matches_owner(
            &import,
            &owners[0],
            Path::new("svc/a/tests/test_core.py"),
        )
    };
    let package = ["svc/a/src/core/__init__.py", "svc/a/src/core/impl.py"];
    // Positive control: no rival, the re-exporting package name identifies the owner.
    assert!(identifies(&package));
    // A plain module beside the project's `src/` loads instead on some paths.
    assert!(!identifies(&[package[0], package[1], "svc/a/core.py"]));
    // So does one at the repository root.
    assert!(!identifies(&[package[0], package[1], "core.py"]));
    // A plain `core.py` of a different project does not shadow this one.
    assert!(identifies(&[package[0], package[1], "svc/b/core.py"]));
}

/// #13988: the receiver spelling `core.price(...)` for `import core` is gated
/// like the `from core import price` form: a same-project plain `core.py`
/// shadows the re-exporting package, so no owner callee is produced; without
/// that rival the spelling keeps its credit (discriminating pair).
#[test]
fn reexport_package_receiver_spelling_is_withheld_when_the_package_is_shadowed() {
    let owner = PythonOwner {
        name: "price".to_string(),
        qualified_name: "price".to_string(),
        file: PathBuf::from("svc/a/src/core/impl.py"),
        start_line: 1,
        end_line: 4,
        owner_kind: Some(OwnerKind::Function),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: vec!["core".to_string()],
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    let mut test = align_importing_test("core", "");
    test.file = PathBuf::from("svc/a/tests/test_core.py");
    let callees = |sources: &[&str]| {
        let sources = sources.iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut owners = vec![owner.clone()];
        super::related_tests::apply_src_module_ambiguity(&mut owners, sources.iter());
        super::related_tests::owner_module_callees(&test, &owners[0])
    };
    let package = ["svc/a/src/core/__init__.py", "svc/a/src/core/impl.py"];
    let receiver = "core.price".to_string();
    // Positive control: no rival, `import core` + `core.price(...)` is an owner spelling.
    assert!(callees(&package).contains(&receiver));
    // A plain module beside the project's `src/` shadows the package name.
    assert!(!callees(&[package[0], package[1], "svc/a/core.py"]).contains(&receiver));
    // A plain module at the repository root shadows it by full module path.
    assert!(!callees(&[package[0], package[1], "core.py"]).contains(&receiver));
    // Neither a sibling's plain module nor its src root shadows this receiver.
    // Only the src root produces a rival short name for the project-root check.
    assert!(callees(&[package[0], package[1], "svc/b/core.py"]).contains(&receiver));
    assert!(callees(&[package[0], package[1], "svc/b/src/core.py"]).contains(&receiver));
}

/// #13745: a src short name that a plain module of the same project also
/// produces identifies neither; the same short name with no such rival keeps
/// its credit (discriminating pair).
#[test]
fn src_short_name_with_a_same_project_plain_module_identifies_neither() {
    let owner = |file: &str| PythonOwner {
        name: "price".to_string(),
        qualified_name: "price".to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 4,
        owner_kind: Some(OwnerKind::Function),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    let import = |module: &str| PythonImport {
        imported: "price".to_string(),
        alias: "price".to_string(),
        source_module: module.to_string(),
    };
    let identifies = |sources: &[&str], owner_file: &str, module: &str, test: &str| {
        let sources = sources
            .iter()
            .map(|file| PathBuf::from(*file))
            .collect::<Vec<_>>();
        let mut owners = vec![owner(owner_file)];
        super::related_tests::apply_src_module_ambiguity(&mut owners, sources.iter());
        import_source_module_matches_owner(&import(module), &owners[0], Path::new(test))
    };
    // Positive control: no rival, the short name identifies the owner.
    assert!(identifies(
        &["svc/a/src/core.py"],
        "svc/a/src/core.py",
        "core",
        "svc/a/tests/test_core.py"
    ));
    // A repo-root `core.py` (full path `core`) is a rival from every test.
    let root_rival = ["svc/a/src/core.py", "core.py"];
    assert!(!identifies(
        &root_rival,
        "svc/a/src/core.py",
        "core",
        "svc/a/tests/test_core.py"
    ));
    // A top-level module beside the project's `src/` is a rival too.
    let sibling_rival = ["svc/a/src/core.py", "svc/a/core.py"];
    assert!(!identifies(
        &sibling_rival,
        "svc/a/src/core.py",
        "core",
        "svc/a/tests/test_core.py"
    ));
    // The full repository path stays unambiguous.
    assert!(identifies(
        &sibling_rival,
        "svc/a/src/core.py",
        "svc.a.src.core",
        "svc/a/tests/test_core.py"
    ));
    // A top-level module of a different project does not shadow this one.
    assert!(identifies(
        &["svc/a/src/core.py", "svc/b/core.py"],
        "svc/a/src/core.py",
        "core",
        "svc/a/tests/test_core.py"
    ));
    // The repo-root module keeps its credit for tests outside the src
    // project, and loses it inside (the src project's rival claims them).
    assert!(identifies(
        &root_rival,
        "core.py",
        "core",
        "tests/test_core.py"
    ));
    assert!(!identifies(
        &root_rival,
        "core.py",
        "core",
        "svc/a/tests/test_core.py"
    ));
    // A root `src/core.py` beside a root `core.py` shadows both.
    let same_root = ["src/core.py", "core.py"];
    assert!(!identifies(
        &same_root,
        "src/core.py",
        "core",
        "tests/test_core.py"
    ));
    assert!(!identifies(
        &same_root,
        "core.py",
        "core",
        "tests/test_core.py"
    ));
}

#[test]
fn same_stem_related_handles_missing_stems() {
    let owner = PythonOwner {
        name: "apply_discount".to_string(),
        qualified_name: "apply_discount".to_string(),
        file: PathBuf::from(""),
        start_line: 1,
        end_line: 1,
        owner_kind: Some(OwnerKind::Function),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    let test = PythonTest {
        setup_receivers: Vec::new(),
        fixture_defs: Vec::new(),
        value_helpers: Vec::new(),
        replacing_helpers: Vec::new(),
        direct_parametrized: Vec::new(),
        unsettled_indirect: Vec::new(),
        parametrize_argnames: Vec::new(),
        parametrized_constructions: Vec::new(),
        module_classes: Default::default(),
        collected_from: None,
        constant_rebinding: Default::default(),
        taken_exit: None,
        warning_may_fail: false,
        django_requests: Default::default(),
        name: "test_x".to_string(),
        qualified_name: "test_x".to_string(),
        file: PathBuf::from("tests/test_pricing.py"),
        line: 1,
        body_text: String::new(),
        dead_ranges: Vec::new(),
        imports: Default::default(),
        activation_controls: Vec::new(),
        decorators: Vec::new(),
        fixtures: Vec::new(),
        parametrized: false,
        parametrize: None,
        simple_literal_parametrize: false,
        generated_inputs: Vec::new(),
        framework: PythonFramework::Pytest,
        file_watches_messages: false,
        doctest_example: false,
        may_be_skipped: false,
        assertions: Vec::new(),
        assertion_admission: super::admission::PythonAssertionAdmission::NoAssertionLike,
        bare_sibling_modules: Vec::new(),
    };
    // An owner with no file stem cannot match by stem.
    assert!(!same_stem_related(&test, &owner));
}

#[test]
fn classify_change_returns_none_when_line_outside_any_owner() {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let tests = Vec::new();
    let finding = classify_change(
        Path::new("src/pricing.py"),
        999,
        "    return amount - 10",
        &owners,
        &tests,
    );
    assert!(finding.is_none());
}

#[test]
fn classify_change_returns_none_for_different_file_owners() {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let tests = Vec::new();
    let finding = classify_change(
        Path::new("src/elsewhere.py"),
        2,
        "    return amount - 10",
        &owners,
        &tests,
    );
    assert!(finding.is_none());
}

#[test]
fn analyze_diff_emits_finding_for_changed_python_file_on_disk() -> Result<(), String> {
    let root = unique_tempdir("analyze-diff-finding")?;
    let production_rel = PathBuf::from("src/pricing.py");
    let test_rel = PathBuf::from("tests/test_pricing.py");
    write_file(
        &root.join(&production_rel),
        "def apply_discount(amount):\n    if amount >= 100:\n        return amount - 10\n    return amount\n",
    )?;
    write_file(
        &root.join(&test_rel),
        "from src.pricing import apply_discount\n\ndef test_apply_discount():\n    assert apply_discount(100) == 90\n",
    )?;

    let adapter = PythonAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![
        ChangedFile {
            path: production_rel.clone(),
            added_lines: vec![crate::analysis::diff::ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "    if amount >= 100:".to_string(),
            }],
            removed_lines: Vec::new(),
        },
        // Test files in the diff are accepted-but-skipped for findings;
        // they still count toward `changed_files`.
        ChangedFile {
            path: test_rel.clone(),
            added_lines: vec![crate::analysis::diff::ChangedLine {
                line: 1,
                new_side_line: 1,
                text: "from src.pricing import apply_discount".to_string(),
            }],
            removed_lines: Vec::new(),
        },
        // Non-python files should not be counted.
        ChangedFile {
            path: PathBuf::from("README.md"),
            added_lines: Vec::new(),
            removed_lines: Vec::new(),
        },
    ];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    // Always try to clean up the tempdir before bubbling errors.
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;

    if result.changed_files != 2 {
        return Err(format!(
            "expected two accepted changed files (production + test), got {}",
            result.changed_files
        ));
    }
    if result.findings.len() != 1 {
        return Err(format!(
            "expected exactly one finding from the production diff line, got {}",
            result.findings.len()
        ));
    }
    let finding = &result.findings[0];
    if finding.class != ExposureClass::Exposed {
        return Err(format!(
            "expected an exposed finding when the related test has a strong oracle, got {:?}",
            finding.class
        ));
    }
    if finding.language != Some(DomainLanguageId::Python) {
        return Err("language metadata should be Python".to_string());
    }
    if finding.language_status != Some(LanguageStatus::Preview) {
        return Err("language status should be Preview".to_string());
    }
    Ok(())
}

/// #10125: the workspace foreign-write index is built once per run. A rebuild
/// per changed file would parse every workspace source again for each one.
#[test]
fn analyze_diff_parses_the_workspace_once_however_many_files_changed() -> Result<(), String> {
    fn parses_for(changed_modules: usize) -> Result<(usize, usize), String> {
        let root = unique_tempdir("analyze-diff-parse-once")?;
        let mut changed_files = Vec::new();
        for index in 0..3 {
            let module = PathBuf::from(format!("settings{index}.py"));
            write_file(&root.join(&module), &format!("LIMIT{index} = 12\n"))?;
            write_file(
                &root.join(format!("test_settings{index}.py")),
                &format!(
                    "from settings{index} import LIMIT{index}\n\n\ndef test_limit():\n    assert LIMIT{index} == 10\n"
                ),
            )?;
            if index < changed_modules {
                changed_files.push(ChangedFile {
                    path: module,
                    added_lines: vec![crate::analysis::diff::ChangedLine {
                        line: 1,
                        new_side_line: 1,
                        text: format!("LIMIT{index} = 12"),
                    }],
                    removed_lines: vec![crate::analysis::diff::ChangedLine {
                        line: 1,
                        new_side_line: 1,
                        text: format!("LIMIT{index} = 10"),
                    }],
                });
            }
        }
        let options = AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: crate::analysis::AnalysisMode::Draft,
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
        };
        super::module_value::FOREIGN_PARSES.with(|parses| parses.set(0));
        let result = PythonAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
        let parses = super::module_value::FOREIGN_PARSES.with(std::cell::Cell::get);
        let cleanup = std::fs::remove_dir_all(&root);
        let result = result?;
        cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;
        Ok((parses, result.findings.len()))
    }

    let (one_parses, one_findings) = parses_for(1)?;
    let (three_parses, three_findings) = parses_for(3)?;
    assert_eq!(one_findings, 1, "one changed constant is one finding");
    assert_eq!(
        three_findings, 3,
        "three changed constants are three findings"
    );
    assert_eq!(
        one_parses, 6,
        "each of the six workspace sources is parsed once"
    );
    assert_eq!(
        three_parses, one_parses,
        "changing more files must not parse the workspace again"
    );
    Ok(())
}

/// #10750: an owner's related tests are found once per run. A scan per
/// changed line re-read every workspace test for each line of the same owner
/// (pandas: ~23k tests times every changed line).
#[test]
fn analyze_diff_shares_one_alignment_index_across_owners() -> Result<(), String> {
    let root = unique_tempdir("analyze-diff-alignment-index")?;
    let module = PathBuf::from("pricing.py");
    write_file(
        &root.join(&module),
        "def price(x):\n    return x + 2\n\n\ndef tax(x):\n    return x * 3\n",
    )?;
    write_file(
        &root.join("test_pricing.py"),
        "from pricing import price, tax\n\n\ndef test_price():\n    assert price(1) == 3\n\n\ndef test_tax():\n    assert tax(1) == 3\n",
    )?;
    let changed = |line: usize, text: &str| crate::analysis::diff::ChangedLine {
        line,
        new_side_line: line,
        text: text.to_string(),
    };
    let changed_files = vec![ChangedFile {
        path: module,
        added_lines: vec![
            changed(2, "    return x + 2"),
            changed(6, "    return x * 3"),
        ],
        removed_lines: vec![
            changed(2, "    return x + 1"),
            changed(6, "    return x * 2"),
        ],
    }];
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    super::sink_alignment::ALIGNMENT_PREPS.with(|preps| preps.set(0));
    super::sink_alignment::ALIGNMENT_LOOKUPS.with(|lookups| lookups.set(0));
    let result = PythonAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
    let preps = super::sink_alignment::ALIGNMENT_PREPS.with(std::cell::Cell::get);
    let lookups = super::sink_alignment::ALIGNMENT_LOOKUPS.with(std::cell::Cell::get);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;
    assert_eq!(result.findings.len(), 2, "one finding per changed owner");
    assert_eq!(preps, 2, "each owner gets its own alias tokens");
    assert_eq!(lookups, 1, "every owner reads the run's one test index");
    Ok(())
}

#[test]
fn analyze_diff_scans_related_tests_once_per_owner() -> Result<(), String> {
    fn scans_for(changed_lines: usize) -> Result<(usize, usize, usize), String> {
        let root = unique_tempdir("analyze-diff-related-once")?;
        let module = PathBuf::from("pricing.py");
        write_file(
            &root.join(&module),
            "def price(x):\n    a = x + 2\n    b = a * 3\n    return b - 4\n",
        )?;
        write_file(
            &root.join("test_pricing.py"),
            "from pricing import price\n\n\ndef test_price():\n    assert price(1) == 5\n",
        )?;
        let pairs = [
            ("    a = x + 2", "    a = x + 1"),
            ("    b = a * 3", "    b = a * 2"),
            ("    return b - 4", "    return b - 3"),
        ];
        let mut added_lines = Vec::new();
        let mut removed_lines = Vec::new();
        for (index, (new, old)) in pairs.iter().take(changed_lines).enumerate() {
            added_lines.push(crate::analysis::diff::ChangedLine {
                line: index + 2,
                new_side_line: index + 2,
                text: (*new).to_string(),
            });
            removed_lines.push(crate::analysis::diff::ChangedLine {
                line: index + 2,
                new_side_line: index + 2,
                text: (*old).to_string(),
            });
        }
        let changed_files = vec![ChangedFile {
            path: module,
            added_lines,
            removed_lines,
        }];
        let options = AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: crate::analysis::AnalysisMode::Draft,
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
        };
        super::related_tests::RELATED_SCANS.with(|scans| scans.set(0));
        super::sink_alignment::ALIGNMENT_PREPS.with(|preps| preps.set(0));
        let result = PythonAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
        let scans = super::related_tests::RELATED_SCANS.with(std::cell::Cell::get);
        let preps = super::sink_alignment::ALIGNMENT_PREPS.with(std::cell::Cell::get);
        let cleanup = std::fs::remove_dir_all(&root);
        let result = result?;
        cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;
        Ok((scans, preps, result.findings.len()))
    }

    let (one_scans, one_preps, one_findings) = scans_for(1)?;
    let (three_scans, three_preps, three_findings) = scans_for(3)?;
    assert_eq!(one_findings, 1, "one changed line is one finding");
    assert_eq!(three_findings, 3, "three changed lines are three findings");
    assert_eq!(one_scans, 1, "one owner is scanned once");
    assert_eq!(
        three_scans, one_scans,
        "more changed lines of the same owner must not rescan the tests"
    );
    // #10914: the owner's sink-alignment index is built once per run too.
    assert_eq!(one_preps, 1, "one owner builds one alignment index");
    assert_eq!(
        three_preps, one_preps,
        "more changed lines of the same owner must not rebuild the alignment index"
    );
    Ok(())
}

#[test]
fn analyze_diff_suppresses_multiline_docstring_interior_change() -> Result<(), String> {
    let line_4 = "    Cuts the running total by exactly ten units.";
    for source in [
        "def apply_discount(amount):\n    \"\"\"Apply the standard discount.\n\n    Cuts the running total by exactly ten units.\n    \"\"\"\n    if amount >= 100:\n        return amount - 10\n    return amount\n",
        // A string that follows a statement is no docstring, and does as little.
        "def apply_discount(amount):\n    cut = 10 if amount >= 100 else 0\n    \"\"\"\n    Cuts the running total by exactly ten units.\n    \"\"\"\n    return amount - cut\n",
    ] {
        let findings = findings_of_line_4_edit(source, line_4)?;
        if findings != 0 {
            return Err(format!(
                "an edit inside a string statement must emit no probe, got {findings} findings:\n{source}"
            ));
        }
    }
    // The same text in an assigned string is a value.
    let assigned = "def apply_discount(amount):\n    cut = 10 if amount >= 100 else 0\n    note = \"\"\"\n    Cuts the running total by exactly ten units.\n    \"\"\"\n    return amount - cut, note\n";
    if findings_of_line_4_edit(assigned, line_4)? == 0 {
        return Err("an edit inside an assigned string must stay analyzable".to_string());
    }
    Ok(())
}

/// How many findings an edit of line 4 of `source`, which holds `text`, gives.
fn findings_of_line_4_edit(source: &str, text: &str) -> Result<usize, String> {
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: 4,
        new_side_line: 4,
        text: text.to_string(),
    };
    findings_of_edit(
        source,
        vec![line(text)],
        vec![line("    Cuts the running total by a flat ten units.")],
    )
}

/// Quotes put around code switch it off; the diff shows the quotes alone.
#[test]
fn analyze_diff_reads_quotes_put_around_code_as_an_edit() -> Result<(), String> {
    let source = "def apply_discount(amount):\n    cut = 0\n    \"\"\"\n    cut = 10\n    \"\"\"\n    return amount - cut\n";
    let quotes = |line| crate::analysis::diff::ChangedLine {
        line,
        new_side_line: line,
        text: "    \"\"\"".to_string(),
    };
    if findings_of_edit(source, vec![quotes(3), quotes(5)], Vec::new())? == 0 {
        return Err("code that became a string must stay analyzable".to_string());
    }
    Ok(())
}

/// How many findings the edit of `source` gives.
fn findings_of_edit(
    source: &str,
    added_lines: Vec<crate::analysis::diff::ChangedLine>,
    removed_lines: Vec<crate::analysis::diff::ChangedLine>,
) -> Result<usize, String> {
    let root = unique_tempdir("analyze-diff-docstring-interior")?;
    let production_rel = PathBuf::from("src/pricing.py");
    write_file(&root.join(&production_rel), source)?;
    write_file(
        &root.join("tests/test_pricing.py"),
        "from src.pricing import apply_discount\n\ndef test_apply_discount():\n    assert apply_discount(100) == 90\n",
    )?;

    let adapter = PythonAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let changed_files = vec![ChangedFile {
        path: production_rel,
        added_lines,
        removed_lines,
    }];

    let result = adapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;

    Ok(result.findings.len())
}

#[test]
fn analyze_diff_does_not_hide_behavior_after_same_line_docstring() -> Result<(), String> {
    let root = unique_tempdir("analyze-diff-docstring-semicolon")?;
    let production_rel = PathBuf::from("src/value.py");
    write_file(
        &root.join(&production_rel),
        "def value():\n    \"\"\"Documentation.\"\"\"; return 2\n",
    )?;

    let adapter = PythonAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let changed_files = vec![ChangedFile {
        path: production_rel,
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    \"\"\"Documentation.\"\"\"; return 2".to_string(),
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    \"\"\"Documentation.\"\"\"; return 1".to_string(),
        }],
    }];

    let result = adapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;

    if result.findings.is_empty() {
        return Err("behavior after a same-line docstring must remain analyzable".to_string());
    }
    Ok(())
}

#[test]
fn analyze_diff_does_not_hide_code_replaced_by_multiline_docstring() -> Result<(), String> {
    let root = unique_tempdir("analyze-diff-code-to-docstring")?;
    let production_rel = PathBuf::from("src/pricing.py");
    write_file(
        &root.join(&production_rel),
        "def apply_discount(amount):\n    \"\"\"Replacement prose.\n    More replacement prose.\n    \"\"\"\n    return amount\n",
    )?;

    let adapter = PythonAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let changed_files = vec![ChangedFile {
        path: production_rel,
        added_lines: vec![
            crate::analysis::diff::ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "    \"\"\"Replacement prose.".to_string(),
            },
            crate::analysis::diff::ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "    More replacement prose.".to_string(),
            },
            crate::analysis::diff::ChangedLine {
                line: 4,
                new_side_line: 4,
                text: "    \"\"\"".to_string(),
            },
        ],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    return amount - 10".to_string(),
        }],
    }];

    let result = adapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;

    if result.findings.is_empty() {
        return Err(
            "replacing behavioral code with a docstring must remain analyzable".to_string(),
        );
    }
    Ok(())
}

#[test]
fn docstring_ranges_exclude_assigned_strings_and_fstrings() {
    let source = concat!(
        "\"\"\"Module docs.\n",
        "More module docs.\n",
        "\"\"\"\n",
        "MESSAGE = \"\"\"Assigned text.\n",
        "More assigned text.\n",
        "\"\"\"\n",
        "def render(value):\n",
        "    f\"\"\"{side_effect(value)}\n",
        "formatted text\n",
        "\"\"\"\n",
        "    return MESSAGE\n",
    );
    let facts = extract_source_facts(Path::new("src/messages.py"), source);

    assert_eq!(
        facts.docstring_line_ranges,
        vec![1..=3],
        "only the plain first string expression of a real scope is a docstring"
    );
}

#[test]
fn docstring_ranges_include_attribute_docstrings() {
    let source = concat!(
        "class Box:\n",
        "    name: str\n",
        "    \"\"\"Attribute docs.\n",
        "    More attribute docs.\n",
        "    \"\"\"\n",
        "    size = 1\n",
        "    \"\"\"Size docs.\"\"\"\n",
        "    f(1)\n",
        "    \"\"\"After a call statement.\"\"\"\n",
    );
    let facts = extract_source_facts(Path::new("src/box.py"), source);

    assert_eq!(
        facts.docstring_line_ranges,
        vec![3..=5, 7..=7, 9..=9],
        "a plain string statement of a class body has no runtime effect"
    );
}

#[test]
fn docstring_ranges_cover_every_plain_string_statement() {
    let source = concat!(
        "LIMIT = 1\n",
        "\"\"\"Module attribute docs.\n",
        "More.\"\"\"\n",
        "a = 1; \"shared with code\"\n",
        "b = 2\n",
        "f\"{b}\"\n",
        "c = 3\n",
        "b\"bytes\"\n",
        "def fn():\n",
        "    var = 1\n",
        "    \"\"\"second string\n",
        "    if var is one it applies.\"\"\"\n",
        "    if var:\n",
        "        \"\"\"in a block\"\"\"\n",
        "        var = \"\"\"assigned\n",
        "        text\"\"\"\n",
        "    return var\n",
    );
    let facts = extract_source_facts(Path::new("src/mod.py"), source);

    assert_eq!(
        facts.docstring_line_ranges,
        vec![2..=3, 11..=12, 14..=14],
        "a string that shares its line with code, an f-string, bytes and an assigned string stay code"
    );
}

#[test]
fn analyze_diff_skips_detectable_generated_python_files() -> Result<(), String> {
    let root = unique_tempdir("analyze-diff-generated-file")?;
    let generated_rel = PathBuf::from("src/schema_pb2.py");
    write_file(
        &root.join(&generated_rel),
        "def encode_status(status):\n    return {'status': status, 'version': 2}\n",
    )?;
    write_file(
        &root.join("tests/test_schema.py"),
        "from src.schema_pb2 import encode_status\n\n\
def test_encode_status():\n    assert encode_status('paid')['status'] == 'paid'\n",
    )?;

    let adapter = PythonAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: generated_rel,
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    return {'status': status, 'version': 2}".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;

    if result.changed_files != 0 {
        return Err(format!(
            "expected generated Python diff to be excluded from changed files, got {}",
            result.changed_files
        ));
    }
    if !result.findings.is_empty() {
        return Err(format!(
            "expected generated Python diff to emit no preview findings, got {}",
            result.findings.len()
        ));
    }
    Ok(())
}

#[test]
fn collect_workspace_python_files_skips_excluded_directories() -> Result<(), String> {
    let root = unique_tempdir("workspace-walk")?;
    let included = [
        PathBuf::from("src/keep.py"),
        PathBuf::from("nested/also_keep.py"),
        // Generated-family near-misses must keep being collected (#3672):
        // none of them terminates a generated suffix and none carries the
        // `generated_` prefix.
        PathBuf::from("src/pb2.py"),
        PathBuf::from("src/generated.py"),
        PathBuf::from("src/regenerated_client.py"),
    ];
    let excluded = [
        PathBuf::from(".git/skip.py"),
        PathBuf::from("target/skip.py"),
        PathBuf::from("node_modules/skip.py"),
        PathBuf::from(".ripr/skip.py"),
        PathBuf::from(".direnv/skip.py"),
        PathBuf::from("__pycache__/skip.py"),
        PathBuf::from(".venv/skip.py"),
        PathBuf::from("venv/skip.py"),
        PathBuf::from("env/skip.py"),
        PathBuf::from(".tox/skip.py"),
        PathBuf::from(".nox/skip.py"),
        PathBuf::from("site-packages/skip.py"),
        PathBuf::from(".pytest_cache/skip.py"),
        PathBuf::from(".mypy_cache/skip.py"),
        PathBuf::from("dist/skip.py"),
        PathBuf::from("build/skip.py"),
        // Vendored Python is not project or production source, so diff
        // discovery prunes it too (#3672).
        PathBuf::from("vendor/skip.py"),
        PathBuf::from("src/generated_client.py"),
        PathBuf::from("src/schema_pb2.py"),
        PathBuf::from("src/schema_pb2_grpc.py"),
        PathBuf::from("src/client.generated.py"),
        PathBuf::from("src/client_generated.py"),
        // Not python -> filtered by `accepts_path`.
        PathBuf::from("src/keep.rs"),
        PathBuf::from("docs/README.md"),
    ];
    for rel in included.iter().chain(excluded.iter()) {
        write_file(&root.join(rel), "x = 1\n")?;
    }

    let files = collect_workspace_python_files_with_handwritten(&root, &[], &[]);
    let cleanup = std::fs::remove_dir_all(&root);

    for expected in included.iter() {
        if !files.iter().any(|path| path == expected) {
            let _ = cleanup;
            return Err(format!(
                "expected workspace walker to include {} (got {:?})",
                expected.display(),
                files
            ));
        }
    }
    let still_present_excluded: Vec<_> = excluded
        .iter()
        .filter(|expected| files.iter().any(|path| path == *expected))
        .collect();
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;
    if !still_present_excluded.is_empty() {
        return Err(format!(
            "workspace walker should skip excluded paths but included {:?}",
            still_present_excluded
        ));
    }
    Ok(())
}

#[test]
fn collect_workspace_python_files_returns_empty_for_missing_root() {
    let missing = PathBuf::from(format!(
        "/tmp/ripr-python-coverage-missing-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    assert!(collect_workspace_python_files_with_handwritten(&missing, &[], &[]).is_empty());
}

#[test]
fn declared_handwritten_python_file_under_excluded_dir_is_walked() -> Result<(), String> {
    // #7386: `[languages.python] handwritten_files` admits an exact
    // repository-relative path past the built-in excluded-directory
    // conventions. The declared file is walked; sibling files under the
    // same excluded directory are still skipped.
    let root = unique_tempdir("handwritten-python-walk")?;
    write_file(
        &root.join("build/lib/pipeline.py"),
        "def normalize(value):\n    return value\n",
    )?;
    write_file(&root.join("build/lib/generated_helper.py"), "x = 1\n")?;
    write_file(&root.join("src/keep.py"), "y = 2\n")?;
    let declared = vec!["build/lib/pipeline.py".to_string()];

    let files = collect_workspace_python_files_with_handwritten(&root, &declared, &[]);
    let cleanup = std::fs::remove_dir_all(&root);

    if !files
        .iter()
        .any(|path| path == &PathBuf::from("build/lib/pipeline.py"))
    {
        let _ = cleanup;
        return Err(format!(
            "declared hand-written file must be walked, got {files:?}"
        ));
    }
    if files
        .iter()
        .any(|path| path == &PathBuf::from("build/lib/generated_helper.py"))
    {
        let _ = cleanup;
        return Err(format!(
            "non-declared sibling under the excluded dir must stay skipped, got {files:?}"
        ));
    }
    if !files
        .iter()
        .any(|path| path == &PathBuf::from("src/keep.py"))
    {
        let _ = cleanup;
        return Err(format!("ordinary source must stay walked, got {files:?}"));
    }
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;
    Ok(())
}

#[test]
fn vendor_only_tree_neither_enables_python_nor_enters_diff_inputs() -> Result<(), String> {
    // #3672: vendored Python is not project or production source. A tree
    // whose only Python lives under `vendor` must not enable project
    // detection and must contribute nothing to the diff-mode workspace
    // walk (the source of diff-mode production inputs).
    let root = unique_tempdir("vendor-only-tree")?;
    write_file(&root.join("vendor/dep.py"), "VALUE = 1\n")?;
    write_file(&root.join("src/vendor/dep.py"), "VALUE = 2\n")?;

    let files = collect_workspace_python_files_with_handwritten(&root, &[], &[]);
    let detection_enabled = crate::config::detect_python_project(&root);
    let cleanup = std::fs::remove_dir_all(&root);

    if !files.is_empty() {
        let _ = cleanup;
        return Err(format!(
            "vendor-only Python must not enter the diff workspace, got {files:?}"
        ));
    }
    if detection_enabled {
        let _ = cleanup;
        return Err("vendor-only Python must not enable Python detection".to_string());
    }
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;
    Ok(())
}

#[test]
fn excluded_file_patterns_prune_fixture_paths_from_workspace_walk() -> Result<(), String> {
    let root = unique_tempdir("preview-excluded-patterns")?;
    write_file(
        &root.join("tests/syntax-tests/highlighted/app.py"),
        "VALUE = 1\n",
    )?;
    write_file(&root.join("src/app.py"), "VALUE = 2\n")?;

    let without = collect_workspace_python_files_with_handwritten(&root, &[], &[]);
    let with = collect_workspace_python_files_with_handwritten(
        &root,
        &[],
        &["tests/syntax-tests/**".to_string()],
    );
    let _ = std::fs::remove_dir_all(&root);

    if !without
        .iter()
        .any(|path| path.ends_with("tests/syntax-tests/highlighted/app.py"))
    {
        return Err("fixture path should be discovered before exclusion".to_string());
    }
    if with
        .iter()
        .any(|path| path.starts_with("tests/syntax-tests"))
    {
        return Err(format!(
            "excluded_file_patterns must drop fixture paths, still saw {with:?}"
        ));
    }
    if !with.iter().any(|path| path.ends_with("src/app.py")) {
        return Err("excluded_file_patterns must not drop unrelated sources".to_string());
    }
    Ok(())
}

#[test]
fn analyze_diff_does_not_count_vendor_subtree_changes() -> Result<(), String> {
    // #3672 follow-up: `vendor` is pruned from the diff-mode workspace walk,
    // so no workspace facts can back a changed vendored file and no findings
    // can ever be emitted for it. Diff analysis must skip it BEFORE counting
    // (same treatment as generated names), or the report denominator counts
    // an uninspected file as a handled changed subject.
    let root = unique_tempdir("analyze-diff-vendor-count")?;
    let vendor_rel = PathBuf::from("vendor/dep.py");
    write_file(
        &root.join(&vendor_rel),
        "def encode_status(status):\n    return {'status': status, 'version': 2}\n",
    )?;

    let adapter = PythonAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: vendor_rel,
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    return {'status': status, 'version': 2}".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;

    if result.changed_files != 0 {
        return Err(format!(
            "expected vendored Python change to be excluded from changed files, got {}",
            result.changed_files
        ));
    }
    if !result.findings.is_empty() {
        return Err(format!(
            "expected vendored Python change to emit no preview findings, got {}",
            result.findings.len()
        ));
    }
    Ok(())
}

#[test]
fn analyze_diff_does_not_count_environment_subtree_changes() -> Result<(), String> {
    // Same denominator rule as the vendor case (#3672): `.venv` is an
    // environment subtree excluded from the diff-mode workspace walk, so a
    // changed file under it must not be counted as a handled changed subject.
    let root = unique_tempdir("analyze-diff-venv-count")?;
    let venv_rel = PathBuf::from(".venv/x.py");
    write_file(
        &root.join(&venv_rel),
        "def encode_status(status):\n    return {'status': status, 'version': 2}\n",
    )?;

    let adapter = PythonAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: venv_rel,
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    return {'status': status, 'version': 2}".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;

    if result.changed_files != 0 {
        return Err(format!(
            "expected environment-subtree Python change to be excluded from changed files, got {}",
            result.changed_files
        ));
    }
    if !result.findings.is_empty() {
        return Err(format!(
            "expected environment-subtree Python change to emit no preview findings, got {}",
            result.findings.len()
        ));
    }
    Ok(())
}

#[test]
fn analyze_diff_still_counts_regular_source_changes() -> Result<(), String> {
    // Control for the excluded-subtree skip (#3672 follow-up): a changed
    // regular production file is still counted, proving the skip is scoped
    // to excluded subtrees rather than suppressing the diff loop entirely.
    let root = unique_tempdir("analyze-diff-regular-control")?;
    let source_rel = PathBuf::from("src/x.py");
    write_file(
        &root.join(&source_rel),
        "def encode_status(status):\n    return {'status': status, 'version': 2}\n",
    )?;

    let adapter = PythonAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: source_rel,
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    return {'status': status, 'version': 2}".to_string(),
        }],
        removed_lines: Vec::new(),
    }];

    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;

    if result.changed_files != 1 {
        return Err(format!(
            "expected the regular source change to count as one changed file, got {}",
            result.changed_files
        ));
    }
    Ok(())
}

#[test]
fn related_test_matching_falls_back_to_same_stem_when_no_call() {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        // References the owner without a recognized call shape: a heuristic
        // link requires a reference (RIPR-SPEC-0028).
        "def test_unrelated():\n    handler = apply_discount\n    do_something_else()\n",
    );
    let candidates = related_test_candidates(&owners[0], &tests);
    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        PythonRelationKind::SameStem,
        "same-stem proximity should kick in when no direct or import-alias call is seen"
    );
}

#[test]
fn related_test_matching_uses_test_name_similarity_as_uncertain_relation() -> Result<(), String> {
    let owner_file = Path::new("src/pricing.py");
    let owners = extract_owners(
        owner_file,
        "def apply_discount(amount):\n    return amount - 10\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_checkout.py"),
        "def test_apply_discount_boundary_case():\n    handler = apply_discount\n    assert 90 == 90\n",
    );
    let candidates = related_test_candidates(&owners[0], &tests);
    if candidates.len() != 1 {
        return Err(format!(
            "expected one name-similarity candidate, got {}",
            candidates.len()
        ));
    }
    assert_eq!(
        candidates[0].relation,
        PythonRelationKind::TestNameSimilarity
    );
    let finding = classify_change(owner_file, 2, "    return amount - 10", &owners, &tests)
        .ok_or_else(|| "expected classification".to_string())?;
    assert!(finding.evidence.iter().any(|item| item
        == "related_test_relation: test_name_similarity (test_apply_discount_boundary_case)"));
    assert!(finding.evidence.iter().any(|item| item
        == "related_test_uncertain: test_name_similarity (test_apply_discount_boundary_case)"));
    assert_eq!(finding.related_tests[0].oracle_kind, OracleKind::Unknown);
    Ok(())
}

#[test]
fn related_test_matching_uses_fixture_name_as_uncertain_relation() {
    let owners = extract_owners(
        Path::new("src/pricing.py"),
        "def calculate_fee(amount):\n    return amount + 2\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_checkout.py"),
        "def test_checkout_total(pricing):\n    fee = calculate_fee\n    assert 102 == 102\n",
    );
    let candidates = related_test_candidates(&owners[0], &tests);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].relation, PythonRelationKind::FixtureName);
}

#[test]
fn owner_similarity_keys_cover_qualified_names_modules_and_token_boundaries() -> Result<(), String>
{
    let owners = extract_owners(
        Path::new("src/users.py"),
        "class User:\n    def activate(self):\n        return True\n",
    );
    let method_owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "User.activate")
        .ok_or_else(|| "missing method owner".to_string())?;
    let method_keys = owner_similarity_keys(method_owner);
    assert!(method_keys.contains(&"activate".to_string()));
    assert!(method_keys.contains(&"user_activate".to_string()));
    assert!(method_keys.contains(&"users".to_string()));

    let module_owner = owners
        .iter()
        .find(|owner| owner.qualified_name == "<module>")
        .ok_or_else(|| "missing module owner".to_string())?;
    assert_eq!(
        owner_similarity_keys(module_owner),
        vec!["users".to_string()]
    );

    assert_eq!(
        normalize_similarity_key("__Apply Discount!!"),
        "apply_discount"
    );
    assert!(similarity_key_contains(
        "test_apply_discount_boundary",
        "apply_discount"
    ));
    assert!(similarity_key_contains(
        "apply_discount_boundary",
        "apply_discount"
    ));
    assert!(similarity_key_contains(
        "boundary_apply_discount",
        "apply_discount"
    ));
    assert!(similarity_key_contains("apply_discount", "apply_discount"));
    assert!(!similarity_key_contains(
        "reapply_discounted",
        "apply_discount"
    ));
    assert!(!similarity_key_contains("", "apply_discount"));
    Ok(())
}

#[test]
fn canonical_python_gap_id_is_stable_across_line_movement_and_expression_spacing()
-> Result<(), String> {
    let owner = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n",
    )
    .into_iter()
    .find(|owner| owner.qualified_name == "apply_discount")
    .ok_or_else(|| "missing apply_discount owner".to_string())?;

    let before = canonical_python_gap_for(
        Path::new("src/pricing.py"),
        &owner,
        &ProbeFamily::Predicate,
        "    if amount >= threshold:",
    );
    let after = canonical_python_gap_for(
        Path::new("src/pricing.py"),
        &owner,
        &ProbeFamily::Predicate,
        "        if (amount) >= threshold:",
    );

    assert_eq!(before.id, after.id);
    assert_eq!(
        before.id,
        "gap:python:src/pricing.py:apply_discount:predicate_boundary:predicate:amount>=threshold"
    );
    assert_eq!(before.language, "python");
    assert_eq!(before.file, "src/pricing.py");
    assert_eq!(before.owner, "apply_discount");
    assert_eq!(before.behavior_kind, "predicate_boundary");
    assert_eq!(before.probe_kind, "predicate");
    assert_eq!(before.normalized_discriminator, "amount>=threshold");
    Ok(())
}

#[test]
fn canonical_python_gap_id_distinguishes_owner_behavior_and_discriminator() -> Result<(), String> {
    let pricing_owner = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount, threshold):\n    return amount - 10\n",
    )
    .remove(0);
    let billing_owner = extract_owners(
        Path::new("src/billing.py"),
        "def apply_discount(amount, threshold):\n    return amount - 10\n",
    )
    .remove(0);

    let pricing_return = canonical_python_gap_for(
        Path::new("src/pricing.py"),
        &pricing_owner,
        &ProbeFamily::ReturnValue,
        "    return amount - 10",
    );
    let pricing_error = canonical_python_gap_for(
        Path::new("src/pricing.py"),
        &pricing_owner,
        &ProbeFamily::ErrorPath,
        "    raise ValueError(\"invalid coupon\")",
    );
    let billing_return = canonical_python_gap_for(
        Path::new("src/billing.py"),
        &billing_owner,
        &ProbeFamily::ReturnValue,
        "    return amount - 10",
    );

    assert_ne!(pricing_return.id, pricing_error.id);
    assert_ne!(pricing_return.id, billing_return.id);
    assert_eq!(pricing_return.behavior_kind, "return_value");
    assert_eq!(pricing_return.normalized_discriminator, "amount-10");
    assert_eq!(pricing_error.behavior_kind, "exception_path");
    assert_eq!(
        pricing_error.normalized_discriminator,
        "valueerror_invalid_coupon"
    );
    Ok(())
}

#[test]
fn extract_owners_returns_empty_when_source_is_unparseable() {
    let owners = extract_owners(Path::new("src/oops.py"), "def !!!");
    assert!(owners.is_empty());
}

#[test]
fn extract_tests_returns_empty_when_source_is_unparseable() {
    let tests = extract_tests(Path::new("tests/test_oops.py"), "def !!!");
    assert!(tests.is_empty());
}

#[test]
fn related_test_candidates_break_ties_by_oracle_then_file_then_name() {
    // All three tests share the same relation rank (same_stem), so the
    // sort cascades into the assertion-rank tie-breaker and then into
    // the file/name fallbacks.
    let owner = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    )
    .remove(0);
    let mut tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        "def test_alpha():\n    handler = apply_discount\n    assert 1 == 1\n\ndef test_beta():\n    handler = apply_discount\n    assert 1 == 1\n",
    );
    tests.extend(extract_tests(
        Path::new("tests/pricing_test.py"),
        "def test_alpha():\n    handler = apply_discount\n    assert 1 == 1\n",
    ));
    let candidates = related_test_candidates(&owner, &tests);
    assert!(
        candidates.len() >= 3,
        "expected at least three same-stem candidates, got {}",
        candidates.len()
    );
    // Sort must be deterministic across runs.
    let first_pass: Vec<(String, String)> = candidates
        .iter()
        .map(|candidate| {
            (
                candidate.test.file.display().to_string(),
                candidate.test.name.clone(),
            )
        })
        .collect();
    let second_pass = related_test_candidates(&owner, &tests);
    let second_keys: Vec<(String, String)> = second_pass
        .iter()
        .map(|candidate| {
            (
                candidate.test.file.display().to_string(),
                candidate.test.name.clone(),
            )
        })
        .collect();
    assert_eq!(first_pass, second_keys, "sort must be stable across runs");
}

#[test]
fn find_related_tests_never_projects_parametrize_as_an_oracle() -> Result<(), String> {
    // A parametrized test whose body calls the owner but asserts nothing has
    // no oracle: the parameters are inputs, and the row says no assertion
    // rather than naming the decorator as its check (#5571).
    let owner = extract_owners(
        Path::new("src/pricing.py"),
        "def apply_discount(amount):\n    return amount - 10\n",
    )
    .remove(0);
    let tests = extract_tests(
        Path::new("tests/test_pricing.py"),
        r#"
import pytest
from src.pricing import apply_discount

@pytest.mark.parametrize("amount", [1, 2])
def test_apply_discount(amount):
    apply_discount(amount)
"#,
    );
    let related = find_related_tests(&owner, &tests, None);
    if related.len() != 1 {
        return Err(format!(
            "expected one related test for parametrized matcher, got {}",
            related.len()
        ));
    }
    if related[0].oracle.is_some() {
        return Err(format!(
            "parameterization must not be projected as an oracle, got {:?}",
            related[0].oracle
        ));
    }
    if related[0].oracle_kind != OracleKind::Unknown
        || related[0].oracle_strength != OracleStrength::Unknown
    {
        return Err(format!(
            "an assertion-free row keeps unknown oracle kind and strength, got {:?} {:?}",
            related[0].oracle_kind, related[0].oracle_strength
        ));
    }
    let admission = tests
        .first()
        .map(|test| test.assertion_admission)
        .ok_or("expected the parametrized test to be extracted")?;
    if admission != super::admission::PythonAssertionAdmission::NoAssertionLike {
        return Err(format!(
            "a parametrized call with no assertion is established assertion-free, got {admission:?}"
        ));
    }
    Ok(())
}

fn admission_of(source: &str, test_name: &str) -> Result<&'static str, String> {
    extract_tests(Path::new("tests/test_pricing.py"), source)
        .into_iter()
        .find(|test| test.name == test_name)
        .map(|test| test.assertion_admission.as_str())
        .ok_or_else(|| format!("expected `{test_name}` to be extracted"))
}

#[test]
fn assertion_admission_separates_no_assertion_from_unresolved_assertion_like_forms()
-> Result<(), String> {
    use super::admission::PythonAssertionAdmission as A;
    let recognized = A::Recognized.as_str();
    let none = A::NoAssertionLike.as_str();
    let unresolved = A::Unresolved.as_str();
    let import = "from src.pricing import apply_discount\n";
    let cases: &[(&str, &str, &str)] = &[
        (
            "literal assert",
            "def test_x():\n    assert apply_discount(20) == 10\n",
            recognized,
        ),
        (
            "call and assignment only",
            "def test_x():\n    result = apply_discount(20)\n    apply_discount(result)\n",
            none,
        ),
        (
            "parametrized call only",
            "import pytest\n@pytest.mark.parametrize('amount', [1, 2])\ndef test_x(amount):\n    apply_discount(amount)\n",
            none,
        ),
        (
            "builtins, locals and builtin fixtures",
            "def test_x(tmp_path, monkeypatch):\n    monkeypatch.setenv('A', '1')\n    values = sorted([apply_discount(v) for v in range(3)])\n    path = tmp_path / 'out'\n    path.write_text(str(len(values)))\n",
            none,
        ),
        (
            "production module import",
            "import src.pricing as pricing\ndef test_x():\n    pricing.apply_discount(20)\n",
            none,
        ),
        (
            "plain setup_method",
            "class TestX:\n    def setup_method(self):\n        self.value = apply_discount(20)\n    def test_x(self):\n        apply_discount(self.value)\n",
            none,
        ),
        (
            "autouse=False fixture does not run around tests",
            "import pytest\n@pytest.fixture(autouse=False)\ndef other():\n    return 1\n\ndef test_x():\n    apply_discount(20)\n",
            none,
        ),
        (
            "unittest subTest",
            "import unittest\nclass T(unittest.TestCase):\n    def test_x(self):\n        for v in (1, 2):\n            with self.subTest(v=v):\n                apply_discount(v)\n",
            none,
        ),
        (
            "skip mark stays an activation fact, not admission",
            "import pytest\n@pytest.mark.skip(reason='later')\ndef test_x():\n    apply_discount(20)\n",
            none,
        ),
        (
            "helper stored in a local",
            "from tests.helpers import run_case\ndef test_x():\n    runner = run_case\n    runner(apply_discount(1))\n",
            unresolved,
        ),
        (
            "helper passed to map",
            "from tests.helpers import run_case\ndef test_x():\n    list(map(run_case, [apply_discount(1)]))\n",
            unresolved,
        ),
        (
            "exit stored in a local",
            "import sys\ndef test_x():\n    stop = sys.exit\n    stop(apply_discount(1))\n",
            unresolved,
        ),
        (
            "exec stored in a local",
            "def test_x():\n    run = exec\n    run('apply_discount(1)')\n",
            unresolved,
        ),
        (
            "pytest.warns stored in a local",
            "import pytest\ndef test_x():\n    w = pytest.warns\n    with w(UserWarning):\n        apply_discount(1)\n",
            unresolved,
        ),
        (
            "filterwarnings error mark",
            "import pytest\n@pytest.mark.filterwarnings('error')\ndef test_x():\n    apply_discount(1)\n",
            unresolved,
        ),
        (
            "warnings.simplefilter",
            "import warnings\ndef test_x():\n    warnings.simplefilter('error')\n    apply_discount(1)\n",
            unresolved,
        ),
        (
            "module constant passed as a value",
            "LIMIT = 20\ndef test_x():\n    apply_discount(LIMIT)\n",
            none,
        ),
        (
            "method on a computed value",
            "def test_x(tmp_path):\n    (tmp_path / 'out').write_text(str(apply_discount(1)))\n    'a,b'.split(',')\n",
            none,
        ),
        (
            "pytest.raises",
            "import pytest\ndef test_x():\n    with pytest.raises(ValueError):\n        apply_discount(-1)\n",
            recognized,
        ),
        (
            "assertEqual",
            "import unittest\nclass T(unittest.TestCase):\n    def test_x(self):\n        self.assertEqual(apply_discount(20), 10)\n",
            recognized,
        ),
        (
            "assert_* custom helper",
            "def test_x():\n    assert_payload(apply_discount(20))\n",
            unresolved,
        ),
        (
            "unrecognized unittest assertion",
            "import unittest\nclass T(unittest.TestCase):\n    def test_x(self):\n        self.assertIsNone(apply_discount(20))\n",
            unresolved,
        ),
        (
            "same-module helper with an arbitrary name and a computed argument (a literal one is credited by helper_inline)",
            "def run_case(value):\n    assert apply_discount(value) == 10\n\ndef test_x():\n    run_case(10 + 10)\n",
            unresolved,
        ),
        (
            "same-module helper passed as a value",
            "def run_case(value):\n    assert apply_discount(value) == 10\n\ndef test_x():\n    run = run_case\n    run(20)\n",
            unresolved,
        ),
        (
            "calling another test",
            "def test_y():\n    assert apply_discount(20) == 10\n\ndef test_x():\n    test_y()\n",
            unresolved,
        ),
        (
            "same-module class constructor",
            "class Harness:\n    def __init__(self, value):\n        assert apply_discount(value) == 10\n\ndef test_x():\n    Harness(20)\n",
            unresolved,
        ),
        (
            "helper under a module-level if",
            "import sys\nif sys.version_info > (3,):\n    def run_case(value):\n        assert apply_discount(value) == 10\n\ndef test_x():\n    run_case(20)\n",
            unresolved,
        ),
        (
            "self helper method",
            "class TestX:\n    def _run(self, value):\n        assert apply_discount(value) == 10\n    def test_x(self):\n        self._run(20)\n",
            recognized,
        ),
        (
            "self helper registered as cleanup",
            "import unittest\nclass T(unittest.TestCase):\n    def _verify(self):\n        pass\n    def test_x(self):\n        apply_discount(20)\n        self.addCleanup(self._verify)\n",
            unresolved,
        ),
        (
            "inherited helper from an imported base",
            "from tests.base import Base\nclass TestX(Base):\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "decorated test class",
            "def wrap(cls):\n    return cls\n@wrap\nclass TestX:\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "getattr result stored in a local",
            "import sys\ndef test_x():\n    f = getattr(sys, 'exit')\n    f(apply_discount(20))\n",
            unresolved,
        ),
        (
            "test-support object held as a class attribute",
            "from tests.helpers import ApiChecker\nclass TestX:\n    checker = ApiChecker()\n    def test_x(self):\n        self.checker.run(apply_discount(20))\n",
            unresolved,
        ),
        (
            "helper reached through type(self)",
            "class TestX:\n    def _check(self, value):\n        assert value\n    def test_x(self):\n        type(self)._check(self, apply_discount(20))\n",
            unresolved,
        ),
        (
            "helper reached through __class__",
            "class TestX:\n    def _check(self, value):\n        assert value\n    def test_x(self):\n        self.__class__._check(self, apply_discount(20))\n",
            unresolved,
        ),
        (
            "failing callee through __call__",
            "import sys\ndef test_x():\n    apply_discount(20)\n    sys.exit.__call__(1)\n",
            unresolved,
        ),
        (
            "method on an imported module object",
            "import importlib\ndef test_x():\n    apply_discount(20)\n    importlib.import_module('sys').exit(1)\n",
            unresolved,
        ),
        (
            "local bound from a module registry of helpers",
            "def _verify_one(value):\n    assert value\nHANDLERS = [_verify_one]\ndef test_x():\n    for fn in HANDLERS:\n        fn(apply_discount(20))\n",
            unresolved,
        ),
        (
            "local bound from a module list of same-module objects",
            "class Case:\n    def run(self):\n        assert apply_discount(20)\nCASES = [Case()]\ndef test_x():\n    for case in CASES:\n        case.run()\n",
            unresolved,
        ),
        (
            "chained module globals",
            "def _verify_one(value):\n    assert value\nFIRST = _verify_one\nSECOND = (FIRST,)\ndef test_x():\n    for fn in SECOND:\n        fn(apply_discount(20))\n",
            unresolved,
        ),
        (
            "helper registered by an attribute decorator",
            "HANDLERS = []\n@HANDLERS.append\ndef _verify_one(value):\n    assert value\ndef test_x():\n    for fn in HANDLERS:\n        fn(apply_discount(20))\n",
            unresolved,
        ),
        (
            "helper registered by a module-level call",
            "HANDLERS = []\ndef _verify_one(value):\n    assert value\nHANDLERS.append(_verify_one)\ndef test_x():\n    for fn in HANDLERS:\n        fn(apply_discount(20))\n",
            unresolved,
        ),
        (
            "raise_for_status style check",
            "def test_x():\n    r = apply_discount(20)\n    r.raise_for_status()\n",
            unresolved,
        ),
        (
            "module constant table",
            "CASES = [(20, 10), (30, 20)]\ndef test_x():\n    for price, _ in CASES:\n        apply_discount(price)\n",
            none,
        ),
        (
            "class object bound to a local",
            "class TestX:\n    def _check(self, value):\n        assert value\n    def test_x(self):\n        klass = type(self)\n        klass._check(self, apply_discount(20))\n",
            unresolved,
        ),
        (
            "instance bound to a local",
            "class TestX:\n    def _check(self, value):\n        assert value\n    def test_x(self):\n        t = self\n        t._check(apply_discount(20))\n",
            unresolved,
        ),
        (
            "nested definition with a star-imported decorator",
            "from tests.helpers import *\ndef test_x():\n    @harness\n    def inner():\n        apply_discount(20)\n    inner()\n",
            unresolved,
        ),
        (
            "star-imported helper passed as a value",
            "from tests.helpers import *\ndef test_x():\n    list(map(runner, [apply_discount(20)]))\n",
            unresolved,
        ),
        (
            "local named like an assertion",
            "def test_x():\n    expected = apply_discount(20)\n    print(expected)\n",
            none,
        ),
        (
            "mock assertion method stored in a local",
            "from unittest.mock import Mock\ndef test_x():\n    m = Mock()\n    apply_discount(20, m)\n    f = m.assert_called_once_with\n    f(20)\n",
            unresolved,
        ),
        (
            "validator method passed as a value",
            "from src.schema import Validator\ndef test_x():\n    v = Validator()\n    list(map(v.validate, [apply_discount(20)]))\n",
            unresolved,
        ),
        (
            "inherited assertion method passed as a callback",
            "import unittest\nclass T(unittest.TestCase):\n    def test_x(self):\n        d = apply_discount(20)\n        d.addCallback(self.assertEqual, 5)\n        return d\n",
            unresolved,
        ),
        (
            "inherited fail passed as an errback",
            "import unittest\nclass T(unittest.TestCase):\n    def test_x(self):\n        d = apply_discount(20)\n        d.addErrback(self.fail)\n",
            unresolved,
        ),
        (
            "registry filled by a module-level loop",
            "def _verify_one(value):\n    assert value\nHANDLERS = []\nfor f in (_verify_one,):\n    HANDLERS.append(f)\ndef test_x():\n    for fn in HANDLERS:\n        fn(apply_discount(20))\n",
            unresolved,
        ),
        (
            "built-in fixture name overridden in the module",
            "import pytest\n@pytest.fixture\ndef tmp_path():\n    assert apply_discount(20)\n    return 1\ndef test_x(tmp_path):\n    apply_discount(tmp_path)\n",
            unresolved,
        ),
        (
            "pytestmark through a module alias",
            "import pytest\nmark = pytest.mark.usefixtures('checked_db')\npytestmark = mark\ndef test_x():\n    apply_discount(20)\n",
            unresolved,
        ),
        (
            "project TestCase imported from test support",
            "from tests.base import TestCase\nclass TestX(TestCase):\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "TestCase spelled bare without an import",
            "class TestX(TestCase):\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "unittest TestCase imported by name",
            "from unittest import TestCase\nclass TestX(TestCase):\n    def test_x(self):\n        apply_discount(20)\n",
            none,
        ),
        (
            "unittest module imported under an alias",
            "import unittest as ut\nclass TestX(ut.TestCase):\n    def test_x(self):\n        apply_discount(20)\n",
            none,
        ),
        (
            "class attribute that is a plain constant",
            "class TestX:\n    rate = 20\n    def test_x(self):\n        apply_discount(self.rate)\n",
            none,
        ),
        (
            "dynamic callee",
            "CHECKS = {}\ndef test_x():\n    CHECKS['discount'](apply_discount(20))\n",
            unresolved,
        ),
        (
            "calling a call result",
            "from src.factory import make_checker\ndef test_x():\n    make_checker()(apply_discount(20))\n",
            unresolved,
        ),
        (
            "unknown global",
            "def test_x():\n    roundtrip(apply_discount)\n",
            unresolved,
        ),
        (
            "assert inside a nested function",
            "def test_x():\n    def inner():\n        assert apply_discount(20) == 10\n    inner()\n",
            unresolved,
        ),
        (
            "assertion-like lambda default",
            "def test_x():\n    g = lambda x=verify(apply_discount(1)): x\n",
            unresolved,
        ),
        (
            "explicit raise",
            "def test_x():\n    if apply_discount(20) != 10:\n        raise AssertionError('bad')\n",
            unresolved,
        ),
        (
            "assertion-like call nested in an expression",
            "def test_x():\n    results = [verify(apply_discount(v)) for v in (1, 2)]\n",
            unresolved,
        ),
        (
            "process exit",
            "import sys\ndef test_x():\n    if apply_discount(20) != 10:\n        sys.exit(1)\n",
            unresolved,
        ),
        (
            "pytest.warns",
            "import pytest\ndef test_x():\n    with pytest.warns(UserWarning):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "warns imported from pytest",
            "from pytest import deprecated_call\ndef test_x():\n    with deprecated_call():\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "helper imported from a test-support module",
            "from tests.helpers import run_case\ndef test_x():\n    run_case(20)\n",
            unresolved,
        ),
        (
            "aliased helper from a test-support module",
            "from testutil import roundtrip as rt\ndef test_x():\n    rt(apply_discount)\n",
            unresolved,
        ),
        (
            "helper module imported whole",
            "import tests.support as support\ndef test_x():\n    support.run_case(20)\n",
            unresolved,
        ),
        (
            "same-module decorator",
            "def returns_ok(fn):\n    return fn\n\n@returns_ok\ndef test_x():\n    apply_discount(20)\n",
            unresolved,
        ),
        (
            "opaque fixture",
            "def test_x(checked_client):\n    apply_discount(20)\n",
            unresolved,
        ),
        (
            "request.getfixturevalue",
            "def test_x(request):\n    request.getfixturevalue('db')\n    apply_discount(20)\n",
            unresolved,
        ),
        (
            "uncertain parametrize leaves its argnames opaque",
            "import pytest\nVALUES = [1]\n@pytest.mark.parametrize('amount', VALUES, indirect=True)\ndef test_x(amount):\n    apply_discount(amount)\n",
            unresolved,
        ),
        (
            "request attribute read",
            "def test_x(request):\n    request.config\n    apply_discount(20)\n",
            none,
        ),
        (
            "request.applymarker",
            "import pytest\ndef test_x(request):\n    request.applymarker(pytest.mark.xfail)\n    apply_discount(20)\n",
            unresolved,
        ),
        (
            "request.node.add_marker",
            "import pytest\ndef test_x(request):\n    request.node.add_marker(pytest.mark.skip)\n    apply_discount(20)\n",
            unresolved,
        ),
        (
            "request.addfinalizer",
            "def test_x(request):\n    request.addfinalizer(print)\n    apply_discount(20)\n",
            unresolved,
        ),
        (
            "usefixtures mark",
            "import pytest\n@pytest.mark.usefixtures('db')\ndef test_x():\n    apply_discount(20)\n",
            unresolved,
        ),
        (
            "module pytestmark usefixtures",
            "import pytest\npytestmark = pytest.mark.usefixtures('db')\ndef test_x():\n    apply_discount(20)\n",
            unresolved,
        ),
        (
            "autouse fixture in the module",
            "import pytest\n@pytest.fixture(autouse=True)\ndef guard():\n    yield\n\ndef test_x():\n    apply_discount(20)\n",
            unresolved,
        ),
        (
            "assertion-like setUp",
            "import unittest\nclass T(unittest.TestCase):\n    def setUp(self):\n        self.assertTrue(apply_discount(20))\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "assert in a try body",
            "def test_x():\n    try:\n        verify(apply_discount(20))\n    except ValueError:\n        pass\n",
            unresolved,
        ),
        (
            "assertion-like while test",
            "def test_x():\n    while check(apply_discount(20)):\n        break\n",
            unresolved,
        ),
        (
            "capsys.readouterr and caplog.clear stay inert (control)",
            "def test_x(capsys, caplog):\n    apply_discount(20)\n    capsys.readouterr()\n    caplog.clear()\n",
            none,
        ),
        (
            "recwarn.pop raises AssertionError",
            "def test_x(recwarn):\n    apply_discount(20)\n    recwarn.pop(UserWarning)\n",
            unresolved,
        ),
        (
            "testdir member",
            "def test_x(testdir):\n    apply_discount(20)\n    testdir.runpytest()\n",
            unresolved,
        ),
        (
            "pytester member",
            "def test_x(pytester):\n    apply_discount(20)\n    pytester.runpytest().assert_outcomes(passed=1)\n",
            unresolved,
        ),
        (
            "unittest class without run override (control)",
            "import unittest\nclass T(unittest.TestCase):\n    def helper(self):\n        return 1\n    def test_x(self):\n        apply_discount(20)\n",
            none,
        ),
        (
            "unittest run override asserts",
            "import unittest\nclass T(unittest.TestCase):\n    def run(self, result=None):\n        super().run(result)\n        assert result.wasSuccessful()\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "unittest _callTestMethod override asserts",
            "import unittest\nclass T(unittest.TestCase):\n    def _callTestMethod(self, method):\n        method()\n        assert self.ok\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "unittest __init__ override",
            "import unittest\nclass T(unittest.TestCase):\n    def __init__(self, *a):\n        self.addCleanup(self.assertTrue, False)\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "unittest doCleanups override",
            "import unittest\nclass T(unittest.TestCase):\n    def doCleanups(self):\n        self.assertTrue(False)\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "unittest __init_subclass__ override",
            "import unittest\nclass T(unittest.TestCase):\n    def __init_subclass__(cls, **kw):\n        cls.check_all()\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "unittest debug override",
            "import unittest\nclass T(unittest.TestCase):\n    def debug(self):\n        self.assertTrue(False)\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "unittest __call__ override",
            "import unittest\nclass T(unittest.TestCase):\n    def __call__(self, *a):\n        self.assertTrue(False)\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "unittest _callSetUp override",
            "import unittest\nclass T(unittest.TestCase):\n    def _callSetUp(self):\n        self.assertTrue(False)\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "unittest _callTearDown override",
            "import unittest\nclass T(unittest.TestCase):\n    def _callTearDown(self):\n        self.assertTrue(False)\n    def test_x(self):\n        apply_discount(20)\n",
            unresolved,
        ),
        (
            "assertion-like match guard",
            "def test_x():\n    match apply_discount(20):\n        case 10 if verify(10):\n            pass\n",
            unresolved,
        ),
    ];
    let mut failures = Vec::new();
    for (label, source, expected) in cases {
        let actual = admission_of(&format!("{import}{source}"), "test_x")?;
        if actual != *expected {
            failures.push(format!("{label}: expected {expected}, got {actual}"));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn test_has_mocked_module_recognizes_dotted_patch_decorator() {
    let mocked = PythonTest {
        setup_receivers: Vec::new(),
        fixture_defs: Vec::new(),
        value_helpers: Vec::new(),
        replacing_helpers: Vec::new(),
        direct_parametrized: Vec::new(),
        unsettled_indirect: Vec::new(),
        parametrize_argnames: Vec::new(),
        parametrized_constructions: Vec::new(),
        module_classes: Default::default(),
        collected_from: None,
        constant_rebinding: Default::default(),
        taken_exit: None,
        warning_may_fail: false,
        django_requests: Default::default(),
        name: "test_x".to_string(),
        qualified_name: "test_x".to_string(),
        file: PathBuf::from("tests/test_x.py"),
        line: 1,
        body_text: String::new(),
        dead_ranges: Vec::new(),
        imports: Default::default(),
        // Dotted form like `@mock.patch(...)` must satisfy the
        // `decorator.ends_with(".patch")` branch.
        activation_controls: Vec::new(),
        decorators: vec!["mock.patch".to_string()],
        fixtures: Vec::new(),
        parametrized: false,
        parametrize: None,
        simple_literal_parametrize: false,
        generated_inputs: Vec::new(),
        framework: PythonFramework::Pytest,
        file_watches_messages: false,
        doctest_example: false,
        may_be_skipped: false,
        assertions: Vec::new(),
        assertion_admission: super::admission::PythonAssertionAdmission::NoAssertionLike,
        bare_sibling_modules: Vec::new(),
    };
    assert!(test_has_mocked_module(&mocked));
    let bare = PythonTest {
        setup_receivers: Vec::new(),
        fixture_defs: Vec::new(),
        value_helpers: Vec::new(),
        replacing_helpers: Vec::new(),
        direct_parametrized: Vec::new(),
        unsettled_indirect: Vec::new(),
        parametrize_argnames: Vec::new(),
        parametrized_constructions: Vec::new(),
        module_classes: Default::default(),
        collected_from: None,
        constant_rebinding: Default::default(),
        taken_exit: None,
        warning_may_fail: false,
        django_requests: Default::default(),
        name: "test_y".to_string(),
        qualified_name: "test_y".to_string(),
        file: PathBuf::from("tests/test_y.py"),
        line: 1,
        body_text: String::new(),
        dead_ranges: Vec::new(),
        imports: Default::default(),
        activation_controls: Vec::new(),
        decorators: vec!["patch".to_string()],
        fixtures: Vec::new(),
        parametrized: false,
        parametrize: None,
        simple_literal_parametrize: false,
        generated_inputs: Vec::new(),
        framework: PythonFramework::Pytest,
        file_watches_messages: false,
        doctest_example: false,
        may_be_skipped: false,
        assertions: Vec::new(),
        assertion_admission: super::admission::PythonAssertionAdmission::NoAssertionLike,
        bare_sibling_modules: Vec::new(),
    };
    assert!(test_has_mocked_module(&bare));
    let clean = PythonTest {
        setup_receivers: Vec::new(),
        fixture_defs: Vec::new(),
        value_helpers: Vec::new(),
        replacing_helpers: Vec::new(),
        direct_parametrized: Vec::new(),
        unsettled_indirect: Vec::new(),
        parametrize_argnames: Vec::new(),
        parametrized_constructions: Vec::new(),
        module_classes: Default::default(),
        collected_from: None,
        constant_rebinding: Default::default(),
        taken_exit: None,
        warning_may_fail: false,
        django_requests: Default::default(),
        name: "test_z".to_string(),
        qualified_name: "test_z".to_string(),
        file: PathBuf::from("tests/test_z.py"),
        line: 1,
        body_text: String::new(),
        dead_ranges: Vec::new(),
        imports: Default::default(),
        activation_controls: Vec::new(),
        decorators: vec!["pytest.mark.skip".to_string()],
        fixtures: Vec::new(),
        parametrized: false,
        parametrize: None,
        simple_literal_parametrize: false,
        generated_inputs: Vec::new(),
        framework: PythonFramework::Pytest,
        file_watches_messages: false,
        doctest_example: false,
        may_be_skipped: false,
        assertions: Vec::new(),
        assertion_admission: super::admission::PythonAssertionAdmission::NoAssertionLike,
        bare_sibling_modules: Vec::new(),
    };
    assert!(!test_has_mocked_module(&clean));
}

#[test]
fn contains_dynamic_dispatch_detects_registry_indexed_call() {
    // Hits the second branch of `contains_dynamic_dispatch` - a
    // bracketed index followed by an open-paren `]( ` - which the
    // existing fixture only exercised via `getattr(`.
    assert!(contains_dynamic_dispatch("    return registry[key]()"));
    assert!(!contains_dynamic_dispatch("    return registry[key]"));
    assert!(!contains_dynamic_dispatch("    return notify()"));
}

#[test]
fn contains_dynamic_dispatch_reads_getattr_as_a_bare_call_name() {
    assert!(contains_dynamic_dispatch("    return getattr(x, 'a')"));
    // A space before `(` is still a call (RIPR-SPEC-0238 example 33).
    assert!(contains_dynamic_dispatch("    return getattr (x, 'a')"));
    assert!(contains_dynamic_dispatch(
        "    return builtins.getattr(x, 'a')"
    ));
    // Another identifier ending in `getattr` is not the builtin (example 28).
    assert!(!contains_dynamic_dispatch("    return my_getattr(x)"));
    assert!(!contains_dynamic_dispatch("    return getattr_default"));
}

#[test]
fn contains_metaprogramming_reads_type_and_setattr_calls_with_a_space() {
    assert!(contains_metaprogramming(
        "    return type (name, bases, ns)"
    ));
    assert!(contains_metaprogramming("    setattr (o, 'a', 1)"));
    assert!(!contains_metaprogramming("    return content_type(x)"));
    assert!(!contains_metaprogramming("    return type_name(x)"));
}

#[test]
fn contains_dynamic_import_detects_runtime_import_calls() {
    assert!(contains_dynamic_import(
        "    return importlib.import_module(module_name).handle(payload)"
    ));
    assert!(contains_dynamic_import(
        "    return __import__(module_name).handle(payload)"
    ));
    assert!(contains_dynamic_import(
        "    return __import__ (module_name).handle(payload)"
    ));
    assert!(!contains_dynamic_import(
        "    return imported_module.handle(payload)"
    ));
    assert!(!contains_dynamic_import(
        "    note = \"call importlib.import_module(module_name)\""
    ));
    assert!(!contains_dynamic_import(
        "    return payload  # __import__(module_name)"
    ));
    assert!(!contains_dynamic_import(
        "    return not_importlib.import_module(module_name)"
    ));
}

#[test]
fn contains_metaprogramming_detects_metaclass_declarations() {
    assert!(contains_metaprogramming(
        "class InvoiceRecord(metaclass=AuditMeta):"
    ));
    assert!(contains_metaprogramming(
        "class InvoiceRecord(metaclass = AuditMeta):"
    ));
    assert!(!contains_metaprogramming(
        "note = \"class InvoiceRecord(metaclass=AuditMeta):\""
    ));
    assert!(!contains_metaprogramming(
        "class InvoiceRecord:  # metaclass=AuditMeta"
    ));
    assert!(!contains_metaprogramming("record.metaclass = AuditMeta"));
}

#[test]
fn looks_like_call_expression_rejects_text_without_parens() {
    assert!(!looks_like_call_expression(""));
    assert!(!looks_like_call_expression("name"));
    // Trailing whitespace between identifier and `(` keeps the
    // shape from looking like a real call expression.
    assert!(!looks_like_call_expression("name ("));
}

#[test]
fn classify_change_emits_decorator_evidence_when_owner_has_decorator() -> Result<(), String> {
    // The owner has a non-transparent decorator. The classifier
    // should surface `owner_decorators: ...` in the evidence list,
    // which exercises the `if !owner.decorators.is_empty()` branch.
    let owners = extract_owners(
        Path::new("src/service.py"),
        "@retry(times=3)\ndef total():\n    return 1\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_service.py"),
        "def test_total():\n    assert total() == 1\n",
    );
    let finding = classify_change(
        Path::new("src/service.py"),
        2,
        "    return 1",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    let evidence_joined = finding.evidence.join("\n");
    if !evidence_joined.contains("owner_decorators: ") {
        return Err(format!(
            "expected owner_decorators evidence line, got: {evidence_joined}"
        ));
    }
    if !evidence_joined.contains("retry") {
        return Err(format!(
            "expected `retry` decorator to be listed, got: {evidence_joined}"
        ));
    }
    if finding.canonical_gap.is_some() {
        return Err("static-limit Python findings should not carry canonical gaps yet".to_string());
    }
    Ok(())
}

#[test]
fn classify_change_emits_pytest_repair_evidence() -> Result<(), String> {
    let owners = extract_owners(
        Path::new("src/checkout.py"),
        "def checkout():\n    return Response(422)\n",
    );
    let tests = extract_tests(
        Path::new("tests/test_checkout.py"),
        r#"
import pytest

@pytest.mark.parametrize("coupon", ["expired"])
def test_checkout_expired_coupon(client, caplog, coupon):
    response = checkout()
    assert response.status_code == 422
"#,
    );
    let finding = classify_change(
        Path::new("src/checkout.py"),
        2,
        "    return Response(422)",
        &owners,
        &tests,
    )
    .ok_or_else(|| "expected a finding".to_string())?;
    let evidence_joined = finding.evidence.join("\n");
    for expected in [
        "test_fixtures: caplog, client, coupon",
        "test_parametrized: pytest",
        "test_oracle_shape: status_code_assertion",
    ] {
        if !evidence_joined.contains(expected) {
            return Err(format!(
                "expected evidence `{expected}`, got: {evidence_joined}"
            ));
        }
    }
    Ok(())
}

#[test]
fn oracle_for_call_returns_none_for_unknown_callable() -> Result<(), String> {
    // The `_ => None` arm of `oracle_for_call` is the harness for
    // every non-oracle call shape inside a test body.
    let tests = extract_tests(
        Path::new("tests/test_unknown.py"),
        "def test_unknown_call():\n    something_random(payload)\n",
    );
    if tests.len() != 1 {
        return Err(format!("expected single test, got {}", tests.len()));
    }
    if !tests[0].assertions.is_empty() {
        return Err(format!(
            "non-oracle calls must not register as assertions, got {:?}",
            tests[0].assertions
        ));
    }
    Ok(())
}

#[test]
fn assertion_from_expr_returns_none_for_non_call_expressions() -> Result<(), String> {
    // A bare expression statement that is not a call must not become
    // an assertion. Use a name reference like `value` to drive the
    // `Expr::Call(call) else return None` branch of `assertion_from_expr`.
    let tests = extract_tests(
        Path::new("tests/test_bare.py"),
        "def test_bare_expression():\n    value\n    other\n",
    );
    if tests.len() != 1 {
        return Err(format!("expected single test, got {}", tests.len()));
    }
    if !tests[0].assertions.is_empty() {
        return Err(format!(
            "expression statements without calls must not assert, got {:?}",
            tests[0].assertions
        ));
    }
    Ok(())
}

#[test]
fn visit_workspace_returns_silently_when_directory_is_unreadable() {
    // Pointing the workspace walk at a non-existent directory must hit
    // the `Err(_) => return;` early exit without panicking.
    let mut out = Vec::new();
    super::workspace::visit_workspace_with_handwritten(
        Path::new("/definitely-not-a-real-dir-ripr"),
        Path::new("/definitely-not-a-real-dir-ripr"),
        &[],
        &[],
        &mut Default::default(),
        &mut |file| out.push(file),
    );
    assert!(out.is_empty());
}

#[test]
fn async_test_inside_unittest_class_is_marked_as_unittest_framework() -> Result<(), String> {
    // The `async def test_*` arm of `collect_tests_from_statements`
    // has a branch where the test is inside a unittest.TestCase
    // class. Exercising it pins the `framework: "unittest"` literal
    // for async tests.
    let tests = extract_tests(
        Path::new("tests/test_async_unittest.py"),
        r#"
import unittest

class Async(unittest.TestCase):
    async def test_async_path(self):
        self.assertEqual(await compute(), 1)
"#,
    );
    let async_test = tests
        .iter()
        .find(|test| test.name == "test_async_path")
        .ok_or_else(|| {
            format!(
                "expected `test_async_path`, got names {:?}",
                tests.iter().map(|t| t.name.as_str()).collect::<Vec<_>>()
            )
        })?;
    if async_test.framework != PythonFramework::Unittest {
        return Err(format!(
            "async test inside unittest.TestCase should be unittest, got {}",
            async_test.framework.as_str()
        ));
    }
    Ok(())
}

#[test]
fn expr_full_name_returns_none_for_unsupported_decorator_shapes() {
    // A `parametrize` decorator whose target uses subscript syntax
    // like `pytest.mark.parametrize["int"]` is not a Name / Attribute
    // / Call. `decorator_names` should silently drop it via the
    // `_ => None` arm in `expr_full_name`, leaving the test's
    // recognized decorator list empty.
    let tests = extract_tests(
        Path::new("tests/test_unsupported_decorator.py"),
        r#"
import pytest

@pytest.mark.parametrize[int]("amount", [1])
def test_apply_discount(amount):
    apply_discount(amount)
"#,
    );
    // The decorator should be silently filtered out - meaning the
    // test does not get marked as parametrized via the recognized
    // shapes.
    if let Some(test) = tests.first() {
        assert!(
            !test
                .decorators
                .iter()
                .any(|decorator| decorator.contains("parametrize")),
            "subscript decorator shape should not yield a parametrize name; got {:?}",
            test.decorators
        );
    }
}

#[test]
fn line_uses_imported_symbol_matches_attribute_access_on_imported_alias() {
    let symbol = PythonImport {
        imported: "logger".to_string(),
        alias: "log".to_string(),
        source_module: String::new(),
    };
    // `log.warn(...)` exercises the `text.contains("{}.")` arm of
    // `line_uses_imported_symbol`, since the `(` form follows the
    // attribute access only after a dot.
    let imports = vec![symbol];
    assert!(line_uses_imported_symbol(
        "    log.warn(\"problem\")",
        &imports
    ));
    // A bare identifier with no dot and no call form should not match.
    assert!(!line_uses_imported_symbol("    unrelated", &imports));
}

/// RIPR-SPEC-0238 rule 8: an imported name is read as a token. `pos.x` and
/// `repos(` merely end in `os`; a real use, a use after an operator or
/// bracket, and an f-string field still count.
#[test]
fn an_import_alias_is_matched_as_a_whole_name() {
    let os = vec![PythonImport {
        imported: "os".to_string(),
        alias: "os".to_string(),
        source_module: String::new(),
    }];
    for line in [
        "    return pos.x + 2",
        "    return repos(x)",
        "    return other.os.getcwd()",
        "    return cosmos.get(x)",
    ] {
        assert!(!line_uses_imported_symbol(line, &os), "{line}");
    }
    for line in [
        "    return os.getcwd()",
        "    return x + os.cpu_count()",
        "    return (os.getcwd())",
        "    return f\"{os.getcwd()}\"",
        "    return os(x)",
    ] {
        assert!(line_uses_imported_symbol(line, &os), "{line}");
    }
}

/// #21212 cause 11: attrs `if iskeyword(name):` and packaging
/// `version = cast("AppleVersion", ...)` read "cannot tell" only because the
/// called function is imported. A pure standard-library function needs no
/// import graph; environment readers and project imports still do.
#[test]
fn a_pure_standard_function_call_is_not_an_unresolved_import() {
    let import = |imported: &str, alias: &str, source_module: &str| PythonImport {
        imported: imported.to_string(),
        alias: alias.to_string(),
        source_module: source_module.to_string(),
    };
    let pure = vec![
        import("iskeyword", "iskeyword", "keyword"),
        import("cast", "cast", "typing"),
        import("cast", "typed", "typing_extensions"),
    ];
    for line in [
        "    if iskeyword(name):",
        "    version = cast(\"AppleVersion\", tuple(map(int, release.split(\".\")[:2])))",
        "    return typed(int, x)",
    ] {
        assert!(!line_uses_imported_symbol(line, &pure), "{line}");
    }
    // The same names from another module, an attribute use, or an
    // environment reader on the same line keep the limit.
    let other = vec![
        import("iskeyword", "iskeyword", "src.names"),
        import("cast", "cast", "src.casting"),
    ];
    assert!(line_uses_imported_symbol("    if iskeyword(name):", &other));
    assert!(line_uses_imported_symbol(
        "    return cast.value",
        &[import("cast", "cast", "typing")]
    ));
    let mixed = vec![
        import("cast", "cast", "typing"),
        import("platform", "platform", ""),
    ];
    assert!(line_uses_imported_symbol(
        "    version = cast(str, platform.release())",
        &mixed
    ));
}

/// `file=sys.stderr` on a `print` names a standard stream; any other `sys`
/// attribute use is still an imported symbol the adapter does not resolve.
#[test]
fn print_to_a_standard_stream_is_not_an_unresolved_import() {
    let sys = vec![PythonImport {
        imported: "sys".to_string(),
        alias: "sys".to_string(),
        source_module: String::new(),
    }];
    for line in [
        "    print(f\"warning: {message}\", file=sys.stderr)",
        "    print(message, file = sys.stdout)",
        "    print(message, flush=True, file=sys.stderr)",
    ] {
        assert!(!line_uses_imported_symbol(line, &sys), "{line}");
    }
    for line in [
        "    print(message, file=sys.argv)",
        "    print(sys.argv[0], file=sys.stderr)",
        "    print(f\"warning: {message}\", sys.platform, file=sys.stderr)",
        "    print(\"a\", file=sys.stderr) if sys.argv else print(\"b\", file=open(\"f\", \"w\"))",
        "    log(sys.argv, file=sys.stderr); print(\"x\")",
        "    x = fmt(sys.argv, \"file=sys.stderr\"); print(x)",
        "    print(message, file=sys.stderr if flag else other)",
        "    print(message, file=sys.stderr_alt())",
        "    print(message, file=sys.stderr, flush=sys.flags)",
        "    log(message, file=sys.stderr)",
        "    return sys.platform",
        "    print(sys.modules)",
    ] {
        assert!(line_uses_imported_symbol(line, &sys), "{line}");
    }
}

#[test]
fn classify_probe_shape_assign_with_non_call_rhs_falls_through_to_predicate() {
    // `total = amount + 10` is an assignment whose LHS is a plain
    // identifier and whose RHS does not look like a call. Analysis keeps the
    // conservative predicate default; only the presented shape reads as a
    // value (#13587).
    let (family, delta) = classify_probe_shape("    total = amount + 10");
    assert_eq!(family, ProbeFamily::Predicate);
    assert_eq!(delta, DeltaKind::Control);
}

#[test]
fn plain_local_value_assignment_is_closed() {
    use super::probe_shape::is_python_plain_local_value_assignment as plain;
    for line in [
        "    total = amount + 10",
        "        text = f\"{text} {label(self.deprecated)}\"",
        "    total: int = amount + 10",
        "    items: list[str] = names",
        "    out = yielded + 1",
    ] {
        assert!(plain(line), "{line}");
    }
    for line in [
        "    flag = amount > 10",
        "    flag = amount == 10",
        "    flag = amount != 10",
        "    flag = a and b",
        "    flag = a or b",
        "    flag = not a",
        "    flag = a in items",
        "    flag = a is None",
        "    flag = lambda x: x + 1",
        "    total += amount",
        "    first, second = pair",
        "    if self.deprecated:",
        "    elif amount > 2:",
        "    received = yield value",
        "    received = yield",
        "    data = await fetch_total",
        "    f: lambda x: x = amount + 1",
        "    self.total: int = amount + 10",
        "    a b: int = amount",
        // One-line compound statements and keyword targets.
        "    else: x = 3",
        "    try: x = 3",
        "    finally: x = 3",
        "    except ValueError: x = 3",
        "    except: x = 3",
        "    class: x = 3",
        "    def f(): x = 3",
        "    lambda: x = 3",
        "    return = 3",
        // Chained writes, walrus and keyword arguments inside the right side.
        "    x = y = 1",
        "    x = obj.status = 1",
        "    x = (y := 1)",
        "    x = scale(a) + offset(b=2)",
        // Bare `ident=value` continuations and boolean-call right sides.
        "        timeout=30",
        "    retries=3",
        "    flag = a and(b)",
        "    flag = a or(b)",
        "    flag = x not(y)",
        // Argument, parameter and dict continuations; joined statements.
        "        timeout=30,",
        "        flag=True,",
        "    total = amount + 1,",
        "    total = amount + 1; other = 2",
        "    total = amount + 1;",
        "    def f(a, timeout=30):",
        // Multi-line first line: unbalanced brackets.
        "    total = (amount +",
        "    items = [a,",
        "    data = {\"a\": 1,",
        "    total = amount + \\",
    ] {
        assert!(!plain(line), "{line}");
    }
}

#[test]
fn presented_shape_reads_a_guarded_body_value_edit_as_a_value_only_in_a_callable() {
    use super::probe_shape::presented_python_shape;
    let owners = super::owners_tests::extract_owners(
        Path::new("src/label.py"),
        "def label(deprecated, text):\n    if deprecated:\n        text = text + 1\n    return text\n",
    );
    let owner = owners.iter().find(|owner| owner.name == "label");
    assert!(owner.is_some(), "the function owner must parse");
    let Some(owner) = owner else { return };
    let predicate = (ProbeFamily::Predicate, DeltaKind::Control);
    let value = (ProbeFamily::ReturnValue, DeltaKind::Value);
    let present = |line: &str| presented_python_shape(owner, &predicate.0, &predicate.1, line);
    assert_eq!(present("        text = text + 1"), value);
    // The guard line itself and a comparison assignment stay predicate.
    assert_eq!(present("    if deprecated:"), predicate);
    assert_eq!(present("        flag = text > 1"), predicate);
    // An unindented line is not a body statement.
    assert_eq!(present("text = text + 1"), predicate);
    // A class body or module owner (no callable kind) never re-presents.
    let class_owners = extract_owners(
        Path::new("src/model.py"),
        "class Model:\n    size = 1\n\n    def grow(self):\n        self.size = 2\n",
    );
    for class_owner in class_owners.iter().filter(|candidate| {
        !matches!(
            candidate.owner_kind,
            Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
        )
    }) {
        assert_eq!(
            presented_python_shape(class_owner, &predicate.0, &predicate.1, "    size = 2"),
            predicate,
            "{}",
            class_owner.qualified_name
        );
    }
    // Only the predicate default is ever re-presented.
    assert_eq!(
        presented_python_shape(
            owner,
            &ProbeFamily::SideEffect,
            &DeltaKind::Effect,
            "        text = text + 1"
        ),
        (ProbeFamily::SideEffect, DeltaKind::Effect)
    );
}

#[test]
fn analyze_diff_counts_python_file_but_skips_unreadable_workspace_source() -> Result<(), String> {
    // The walker enumerates a `.py` file we never create on disk.
    // `std::fs::read_to_string` must fail and trigger the
    // `Err(_) => continue;` branch in `analyze_diff`, while the
    // accepted changed-file count keeps growing.
    let root = unique_tempdir("analyze-diff-unreadable")?;
    // Create one valid file and one entry that is a directory rather
    // than a file with a `.py` extension. The directory cannot be
    // read as a source file, so `read_to_string` errors and the
    // workspace loop continues without any owners/tests being
    // collected from it.
    write_file(&root.join("src/keep.py"), "def keep():\n    return 1\n")?;
    let unreadable = root.join("src/looks_like_source.py");
    std::fs::create_dir_all(&unreadable)
        .map_err(|err| format!("create_dir_all({}): {err}", unreadable.display()))?;

    let adapter = PythonAdapter;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let policy = OraclePolicy::default();
    let changed_files = vec![ChangedFile {
        path: PathBuf::from("src/keep.py"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    return 1".to_string(),
        }],
        removed_lines: Vec::new(),
    }];
    let result = adapter.analyze_diff(&options, &policy, &changed_files);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;

    if result.changed_files != 1 {
        return Err(format!(
            "expected 1 accepted changed file, got {}",
            result.changed_files
        ));
    }
    // No test exists, so the lone production change must produce a
    // NoStaticPath finding.
    if result.findings.len() != 1 {
        return Err(format!(
            "expected one NoStaticPath finding, got {} findings",
            result.findings.len()
        ));
    }
    if result.findings[0].class != ExposureClass::NoStaticPath {
        return Err(format!(
            "expected NoStaticPath, got {:?}",
            result.findings[0].class
        ));
    }
    Ok(())
}

#[test]
fn significant_change_tokens_extracts_sink_identifiers_and_literals() {
    let attr = significant_change_tokens("self.status = \"paid\"");
    assert!(attr.iter().any(|t| t == "status"));
    assert!(attr.iter().any(|t| t == "paid"));

    let pred =
        significant_change_tokens("return retry_state.attempt_number > self.max_attempt_number");
    assert!(pred.iter().any(|t| t == "attempt_number"));
    assert!(pred.iter().any(|t| t == "max_attempt_number"));
    assert!(!pred.iter().any(|t| t == "self"));
    assert!(!pred.iter().any(|t| t == "return"));
}

#[test]
fn strong_oracle_observes_owner_distinguishes_aligned_from_orthogonal() {
    let owner = PythonOwner {
        name: "__call__".to_string(),
        qualified_name: "stop_after_attempt.__call__".to_string(),
        file: PathBuf::from("stop.py"),
        start_line: 1,
        end_line: 2,
        // A `__call__` owner is a method in production (its owner_kind is always
        // set); model that here so it is not mistaken for a free function.
        owner_kind: Some(OwnerKind::Method),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    let line = "return retry_state.attempt_number > self.max_attempt_number";
    let strong = |oracle: &str| RelatedTest {
        name: "t".to_string(),
        file: PathBuf::from("t.py"),
        line: 1,
        oracle: Some(oracle.to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    };

    // Strong oracle on a wrapper's return value -> does not observe the owner.
    let orthogonal = [strong("assert run_retry(lambda: \"Hello\") == \"Hello\"")];
    assert!(!strong_oracle_observes_owner(
        &owner,
        line,
        &orthogonal,
        &[]
    ));

    // Strong oracle that references a changed-sink identifier -> aligned.
    let aligned_sink = [strong("assert stop(make_state(attempt_number=3)) is True")];
    assert!(strong_oracle_observes_owner(
        &owner,
        line,
        &aligned_sink,
        &[]
    ));

    // Strong oracle that only names the owner class -> not identity alone
    // (RIPR-SPEC-0238 rule 9): the method may run on another receiver.
    let aligned_name = [strong("assert stop_after_attempt(3) is not None")];
    assert!(!strong_oracle_observes_owner(
        &owner,
        line,
        &aligned_name,
        &[]
    ));

    // Only a weak oracle is present -> nothing strong to credit.
    let weak = [RelatedTest {
        oracle_strength: OracleStrength::Weak,
        ..strong("assert stop(make_state(attempt_number=3))")
    }];
    assert!(!strong_oracle_observes_owner(&owner, line, &weak, &[]));
}

#[test]
fn strong_oracle_observes_owner_resolves_import_alias() {
    let owner = PythonOwner {
        name: "apply_tax".to_string(),
        qualified_name: "apply_tax".to_string(),
        file: PathBuf::from("tax.py"),
        start_line: 1,
        end_line: 2,
        owner_kind: None,
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    let line = "return amount + 2";
    let related = [RelatedTest {
        name: "test_alias".to_string(),
        file: PathBuf::from("t.py"),
        line: 1,
        oracle: Some("assert taxed(10) == 12".to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }];
    // Without the alias import, the oracle names neither owner nor sink.
    assert!(!strong_oracle_observes_owner(&owner, line, &related, &[]));

    // With `apply_tax as taxed`, the oracle's `taxed(...)` observes the owner.
    let alias_test = PythonTest {
        setup_receivers: Vec::new(),
        fixture_defs: Vec::new(),
        value_helpers: Vec::new(),
        replacing_helpers: Vec::new(),
        direct_parametrized: Vec::new(),
        unsettled_indirect: Vec::new(),
        parametrize_argnames: Vec::new(),
        parametrized_constructions: Vec::new(),
        module_classes: Default::default(),
        collected_from: None,
        constant_rebinding: Default::default(),
        taken_exit: None,
        warning_may_fail: false,
        django_requests: Default::default(),
        name: "test_alias".to_string(),
        qualified_name: "test_alias".to_string(),
        file: PathBuf::from("t.py"),
        line: 1,
        body_text: String::new(),
        dead_ranges: Vec::new(),
        imports: vec![PythonImport {
            imported: "apply_tax".to_string(),
            alias: "taxed".to_string(),
            // owner is tax.py — match its module so the alias is identity-bearing.
            source_module: "tax".to_string(),
        }],
        activation_controls: Vec::new(),
        decorators: Vec::new(),
        fixtures: Vec::new(),
        parametrized: false,
        parametrize: None,
        simple_literal_parametrize: false,
        generated_inputs: Vec::new(),
        framework: PythonFramework::Pytest,
        file_watches_messages: false,
        doctest_example: false,
        may_be_skipped: false,
        assertions: Vec::new(),
        assertion_admission: super::admission::PythonAssertionAdmission::NoAssertionLike,
        bare_sibling_modules: Vec::new(),
    };
    assert!(strong_oracle_observes_owner(
        &owner,
        line,
        &related,
        std::slice::from_ref(&alias_test)
    ));
}

fn align_owner(name: &str, qualified: &str) -> PythonOwner {
    PythonOwner {
        name: name.to_string(),
        qualified_name: qualified.to_string(),
        file: PathBuf::from("owner.py"),
        start_line: 1,
        end_line: 2,
        owner_kind: None,
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    }
}

fn align_strong(oracle: &str) -> RelatedTest {
    RelatedTest {
        name: "t".to_string(),
        file: PathBuf::from("t.py"),
        line: 1,
        oracle: Some(oracle.to_string()),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }
}

/// A strong related test (matching [`align_strong`]'s name/file) that imports
/// `imported` from `module`, supplying the free-function module-identity evidence
/// the direct/alias credit now requires. `align_owner` lives in `owner.py`, so the
/// module is usually `"owner"`.
fn align_importing_test(imported: &str, module: &str) -> PythonTest {
    PythonTest {
        activation_controls: Vec::new(),
        setup_receivers: Vec::new(),
        fixture_defs: Vec::new(),
        value_helpers: Vec::new(),
        replacing_helpers: Vec::new(),
        direct_parametrized: Vec::new(),
        unsettled_indirect: Vec::new(),
        parametrize_argnames: Vec::new(),
        parametrized_constructions: Vec::new(),
        module_classes: Default::default(),
        collected_from: None,
        constant_rebinding: Default::default(),
        taken_exit: None,
        warning_may_fail: false,
        django_requests: Default::default(),
        name: "t".to_string(),
        qualified_name: "t".to_string(),
        file: PathBuf::from("t.py"),
        line: 1,
        body_text: String::new(),
        dead_ranges: Vec::new(),
        imports: vec![PythonImport {
            imported: imported.to_string(),
            alias: imported.to_string(),
            source_module: module.to_string(),
        }],
        decorators: Vec::new(),
        fixtures: Vec::new(),
        parametrized: false,
        parametrize: None,
        simple_literal_parametrize: false,
        generated_inputs: Vec::new(),
        framework: PythonFramework::Pytest,
        file_watches_messages: false,
        doctest_example: false,
        may_be_skipped: false,
        assertions: Vec::new(),
        assertion_admission: super::admission::PythonAssertionAdmission::NoAssertionLike,
        bare_sibling_modules: Vec::new(),
    }
}

#[test]
fn sink_alignment_is_direct_when_oracle_names_owner() {
    let owner = align_owner("apply_discount", "apply_discount");
    let line = "return price * (1 - rate)";
    let related = [align_strong("assert apply_discount(100, 0.1) == 90")];
    let all = [align_importing_test("apply_discount", "owner")];
    let a = classify_sink_alignment(&owner, line, &related, &all);
    assert_eq!(a.oracle_alignment, "direct");
    assert_eq!(a.alignment_reason, "strong_oracle_observes_owner_name");
    assert_eq!(
        a.observed_sink.as_deref(),
        Some("assert apply_discount(100, 0.1) == 90")
    );
    assert!(a.observes());
}

#[test]
fn sink_alignment_is_alias_when_oracle_uses_import_alias() {
    let owner = align_owner("apply_tax", "apply_tax");
    let line = "return amount + 2";
    let related = [align_strong("assert taxed(10) == 12")];
    let alias_test = PythonTest {
        setup_receivers: Vec::new(),
        fixture_defs: Vec::new(),
        value_helpers: Vec::new(),
        replacing_helpers: Vec::new(),
        direct_parametrized: Vec::new(),
        unsettled_indirect: Vec::new(),
        parametrize_argnames: Vec::new(),
        parametrized_constructions: Vec::new(),
        module_classes: Default::default(),
        collected_from: None,
        constant_rebinding: Default::default(),
        taken_exit: None,
        warning_may_fail: false,
        django_requests: Default::default(),
        name: "test_alias".to_string(),
        qualified_name: "test_alias".to_string(),
        file: PathBuf::from("t.py"),
        line: 1,
        body_text: String::new(),
        dead_ranges: Vec::new(),
        imports: vec![PythonImport {
            imported: "apply_tax".to_string(),
            alias: "taxed".to_string(),
            // align_owner lives in owner.py — match its module for alias identity.
            source_module: "owner".to_string(),
        }],
        activation_controls: Vec::new(),
        decorators: Vec::new(),
        fixtures: Vec::new(),
        parametrized: false,
        parametrize: None,
        simple_literal_parametrize: false,
        generated_inputs: Vec::new(),
        framework: PythonFramework::Pytest,
        file_watches_messages: false,
        doctest_example: false,
        may_be_skipped: false,
        assertions: Vec::new(),
        assertion_admission: super::admission::PythonAssertionAdmission::NoAssertionLike,
        bare_sibling_modules: Vec::new(),
    };
    let a = classify_sink_alignment(&owner, line, &related, std::slice::from_ref(&alias_test));
    assert_eq!(a.oracle_alignment, "alias");
    assert_eq!(a.alignment_reason, "strong_oracle_observes_import_alias");
    assert!(a.observes());
}

#[test]
fn sink_alignment_is_changed_sink_token_when_oracle_observes_changed_literal() {
    // Oracle observes a changed-sink identifier (`rate`) but not the owner name.
    let owner = align_owner("compute", "compute");
    let line = "return base * rate";
    let related = [align_strong("assert result.rate == 0.1")];
    // The changed_sink_token path now requires free-function module identity, so
    // supply a same-module import of the owner.
    let all = [align_importing_test("compute", "owner")];
    let a = classify_sink_alignment(&owner, line, &related, &all);
    assert_eq!(a.oracle_alignment, "changed_sink_token");
    assert_eq!(
        a.alignment_reason,
        "strong_oracle_observes_changed_sink_token"
    );
    assert!(a.observes());
}

#[test]
fn sink_alignment_is_orthogonal_for_strong_oracle_on_different_sink() {
    // Strong oracle observes a wrapper return — neither the owner nor a changed sink.
    let owner = align_owner("apply_discount", "apply_discount");
    let line = "return price * (1 - rate)";
    let related = [align_strong("assert run(lambda: 5) == 5")];
    let a = classify_sink_alignment(&owner, line, &related, &[]);
    assert_eq!(a.oracle_alignment, "orthogonal");
    assert_eq!(a.alignment_reason, "strong_oracle_observes_different_sink");
    // The decision must stay "not observed" — this is the over-credit guard.
    assert!(!a.observes());
}

#[test]
fn sink_alignment_is_unknown_without_strong_oracle() {
    let owner = align_owner("apply_discount", "apply_discount");
    let line = "return price * (1 - rate)";
    let weak = [RelatedTest {
        oracle_strength: OracleStrength::Weak,
        ..align_strong("assert apply_discount(100, 0.1) is not None")
    }];
    let a = classify_sink_alignment(&owner, line, &weak, &[]);
    assert_eq!(a.oracle_alignment, "unknown");
    assert_eq!(a.alignment_reason, "no_strong_oracle");
    assert_eq!(a.observed_sink, None);
    assert!(!a.observes());
}

#[test]
fn sink_alignment_for_module_owner_requires_a_crediting_assertion() {
    // A strong unrelated row cannot observe a module assignment merely because
    // the changed line has no usable token. Preserve the original counterexample.
    let owner = align_owner("<module>", "<module>");
    let line = "x = 1";
    let related = [align_strong("assert y == 2")];
    let a = classify_sink_alignment(&owner, line, &related, &[]);
    assert_eq!(a.oracle_alignment, "orthogonal");
    assert_eq!(a.alignment_reason, "strong_oracle_observes_different_sink");
    assert_eq!(a.credited, None);
    assert!(!a.observes());
}

#[test]
fn sink_alignment_changed_sink_join_format() {
    let owner = align_owner("compute", "compute");
    let line = "return price * rate";
    let a = classify_sink_alignment(&owner, line, &[], &[]);
    // Significant tokens of the changed line, deduped and comma-joined.
    assert_eq!(a.changed_sink.as_deref(), Some("price, rate"));
    // No related test -> no strong oracle -> unknown.
    assert_eq!(a.oracle_alignment, "unknown");
}

/// Runs the diff adapter over one production file with the given added and
/// removed `(line, text)` pairs (removed lines are paired at the same new-side
/// position) and returns the probed line numbers.
fn probed_lines_for_python_rewrite(
    tag: &str,
    source: &str,
    added: &[(usize, &str)],
    removed: &[(usize, &str)],
) -> Result<Vec<usize>, String> {
    let root = unique_tempdir(tag)?;
    let production_rel = PathBuf::from("src/pricing.py");
    write_file(&root.join(&production_rel), source)?;
    write_file(
        &root.join("tests/test_pricing.py"),
        "from src.pricing import apply_discount\n\ndef test_apply_discount():\n    assert apply_discount(100) == 90\n",
    )?;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let line = |(line, text): &(usize, &str)| crate::analysis::diff::ChangedLine {
        line: *line,
        new_side_line: *line,
        text: (*text).to_string(),
    };
    let changed_files = vec![ChangedFile {
        path: production_rel,
        added_lines: added.iter().map(line).collect(),
        removed_lines: removed.iter().map(line).collect(),
    }];
    let result = PythonAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files);
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;
    let mut lines = result
        .findings
        .iter()
        .map(|finding| finding.probe.location.line)
        .collect::<Vec<_>>();
    lines.sort_unstable();
    Ok(lines)
}

#[test]
fn analyze_diff_rewritten_block_probes_behavior_not_its_comment_or_bracket() -> Result<(), String> {
    // requests 6404f345 shape: a three-line `if` is rewritten as comment +
    // assignment + one-line `if`; git pairs the old `if` header with the comment.
    let lines = probed_lines_for_python_rewrite(
        "rewrite-comment",
        "def apply_discount(amount):\n    # big orders get the discount\n    big = amount >= 100\n    if big and not isinstance(\n        amount, str\n    ):\n        return amount - 10\n    return amount\n",
        &[
            (2, "    # big orders get the discount"),
            (3, "    big = amount >= 100"),
            (4, "    if big and not isinstance("),
            (5, "        amount, str"),
            (6, "    ):"),
        ],
        &[
            (2, "    if amount >= 100 and not isinstance("),
            (3, "        amount, str"),
            (4, "    ):"),
        ],
    )?;
    assert_eq!(
        lines,
        vec![3, 4, 5],
        "comment (2) and `):` (6) carry no probe"
    );
    Ok(())
}

#[test]
fn analyze_diff_keeps_code_replaced_only_by_a_comment() -> Result<(), String> {
    // Commenting code out removes behavior; with nothing else in the run the
    // comment line stays the carrier of that change.
    let lines = probed_lines_for_python_rewrite(
        "commented-out",
        "def apply_discount(amount):\n    # return amount - 10\n    return amount\n",
        &[(2, "    # return amount - 10")],
        &[(2, "    return amount - 10")],
    )?;
    assert_eq!(lines, vec![2]);
    Ok(())
}

#[test]
fn analyze_diff_skips_added_imports_but_keeps_a_repointed_import() -> Result<(), String> {
    let source = "import typing\nfrom decimal import (\n    Decimal,\n)\n\ndef apply_discount(amount):\n    from math import floor\n    return floor(amount) - 10\n";
    // Added imports (module level, multi-line, function-local) are not probes;
    // the changed return is.
    let lines = probed_lines_for_python_rewrite(
        "added-imports",
        source,
        &[
            (1, "import typing"),
            (2, "from decimal import ("),
            (3, "    Decimal,"),
            (4, ")"),
            (7, "    from math import floor"),
            (8, "    return floor(amount) - 10"),
        ],
        &[(7, "    return amount - 10")],
    )?;
    assert_eq!(lines, vec![8], "added imports carry no probe");
    // An import that replaces an import re-points a name and stays analyzed,
    // alone or beside a behavioral line.
    let lines = probed_lines_for_python_rewrite(
        "repointed-import",
        source,
        &[(7, "    from math import floor")],
        &[(7, "    from math import ceil as floor")],
    )?;
    assert_eq!(lines, vec![7]);
    let lines = probed_lines_for_python_rewrite(
        "repointed-import-in-run",
        source,
        &[
            (7, "    from math import floor"),
            (8, "    return floor(amount) - 10"),
        ],
        &[
            (7, "    from math import ceil as floor"),
            (8, "    return floor(amount) - 9"),
        ],
    )?;
    assert_eq!(lines, vec![7, 8]);
    // A name re-pointed inside a parenthesized import is a continuation line
    // that does not start with `import`; the old-side import range keeps it.
    let lines = probed_lines_for_python_rewrite(
        "repointed-parenthesized-import",
        source,
        &[(3, "    Decimal,")],
        &[(3, "    Fraction as Decimal,")],
    )?;
    assert_eq!(lines, vec![3]);
    Ok(())
}

#[test]
fn python_structural_lines_are_recognized() {
    for structural in [
        ")", "    ):", "],", "}", "else:", "  try:", "finally:", ") # done",
    ] {
        assert!(is_python_structural_line(structural), "{structural:?}");
    }
    for behavioral in [
        "    return x",
        "else if",
        "elif x:",
        "except ValueError:",
        "pass",
        "x,",
        "])  + 1",
    ] {
        assert!(!is_python_structural_line(behavioral), "{behavioral:?}");
    }
}

#[test]
fn same_named_function_in_unimported_module_is_not_related() -> Result<(), String> {
    let source = "def quote(total):\n    return round(total * 1.07, 2)\n";
    let owners_for = |files: &[&str]| -> Result<Vec<PythonOwner>, String> {
        let mut owners = Vec::new();
        for file in files {
            owners.extend(
                extract_owners(Path::new(file), source)
                    .into_iter()
                    .filter(|owner| owner.name == "quote"),
            );
        }
        super::related_tests::apply_rival_definition_modules(&mut owners);
        Ok(owners)
    };
    let related = |owner: &PythonOwner, source: &str| -> Result<usize, String> {
        let tests = extract_tests(Path::new("tests/test_a.py"), source);
        if tests.len() != 1 {
            return Err(format!("expected one test, got {}", tests.len()));
        }
        Ok(related_test_candidates(owner, &tests).len())
    };
    let call = "\n\ndef test_a():\n    assert quote(100.0) == 107.0\n";

    let owners = owners_for(&["pkg/a.py", "pkg/b.py"])?;
    let [owner_a, owner_b] = owners.as_slice() else {
        return Err(format!("expected two owners, got {}", owners.len()));
    };
    let imports_a = format!("from pkg.a import quote{call}");
    // Positive control: the module the test imports.
    assert_eq!(related(owner_a, &imports_a)?, 1);
    // The same-named function in a module the test never imports.
    assert_eq!(related(owner_b, &imports_a)?, 0);
    // An aliased import of the other module is still the other module.
    let aliased = "from pkg.a import quote as q\n\ndef test_a():\n    assert q(100.0) == 107.0\n";
    assert_eq!(related(owner_b, aliased)?, 0);
    // Calling the owner through its imported module keeps the relation.
    let both = "from pkg.a import quote\nimport pkg.b\n\ndef test_a():\n    assert quote(100.0) == 107.0\n    assert pkg.b.quote(100.0) == 107.0\n";
    assert_eq!(related(owner_b, both)?, 1);
    // No import of the name (local definition) and a star import stay
    // name-related: only affirmative evidence withholds the relation.
    assert_eq!(related(owner_b, call.trim_start())?, 1);
    assert_eq!(related(owner_b, &format!("from pkg.a import *{call}"))?, 1);
    // An unused import of the owner's module, or of another name from it, is
    // no evidence the test exercises the owner.
    assert_eq!(
        related(
            owner_b,
            &format!("from pkg.a import quote\nfrom pkg.b import helper{call}")
        )?,
        0
    );
    assert_eq!(
        related(
            owner_b,
            &format!("from pkg.a import quote\nimport pkg.b{call}")
        )?,
        0
    );
    // A star import from the owner's module can bind the owner's name even
    // when the foreign function is imported under another alias.
    assert_eq!(
        related(
            owner_b,
            &format!("from pkg.b import *\nfrom pkg.a import quote as q{call}")
        )?,
        1
    );
    // Calling the owner through other module spellings keeps the relation.
    for reaches in [
        "from pkg.a import quote\nfrom pkg import b\n\ndef test_a():\n    assert quote(1.0) == b.quote(1.0)\n",
        "from pkg.a import quote\nimport pkg.b as m\n\ndef test_a():\n    assert quote(1.0) == m.quote(1.0)\n",
    ] {
        assert_eq!(related(owner_b, reaches)?, 1, "{reaches}");
    }
    // A package or facade that is not itself a defining module cannot be told
    // from the owner's module: the relation stays.
    assert_eq!(
        related(owner_b, &format!("from pkg import quote{call}"))?,
        1
    );
    assert_eq!(
        related(owner_b, &format!("from pkg.api import quote{call}"))?,
        1
    );

    // An import root the adapter cannot see (`app/` on sys.path) spells the
    // owner `pricing.discounts`; that is not a different module.
    let owners = owners_for(&["app/pricing/discounts.py", "pricing/discounts.py"])?;
    let [rooted, _] = owners.as_slice() else {
        return Err("expected two owners".to_string());
    };
    assert_eq!(
        related(
            rooted,
            &format!("from pricing.discounts import quote{call}")
        )?,
        1
    );
    // A single definition has no rival to be confused with.
    let owners = owners_for(&["pkg/b.py"])?;
    let [only] = owners.as_slice() else {
        return Err("expected one owner".to_string());
    };
    assert_eq!(related(only, &format!("from pkg.a import quote{call}"))?, 1);
    Ok(())
}

#[test]
fn workspace_pass_withholds_relation_for_same_named_function_in_unimported_module()
-> Result<(), String> {
    // The production path (#8759): the workspace pass records the rival
    // definition, so a test importing `pkg.a.quote` is not related to
    // `pkg/b.py::quote` when that line changes.
    let root = unique_tempdir("analyze-same-named-function")?;
    write_file(
        &root.join("pkg/a.py"),
        "def quote(total):\n    return round(total * 1.07, 2)\n",
    )?;
    write_file(
        &root.join("pkg/b.py"),
        "def quote(total):\n    return round(total * 1.07, 2)\n",
    )?;
    write_file(
        &root.join("tests/test_a.py"),
        "from pkg.a import quote\n\ndef test_a():\n    assert quote(100.0) == 107.0\n",
    )?;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let changed = |path: &str| ChangedFile {
        path: PathBuf::from(path),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    return round(total * 1.07, 2)".to_string(),
        }],
        removed_lines: Vec::new(),
    };
    let analyze = |path: &str| {
        PythonAdapter.analyze_diff(&options, &OraclePolicy::default(), &[changed(path)])
    };
    let rival = analyze("pkg/b.py");
    let imported = analyze("pkg/a.py");
    let cleanup = std::fs::remove_dir_all(&root);
    let (rival, imported) = (rival?, imported?);
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;

    let [rival_finding] = rival.findings.as_slice() else {
        return Err(format!(
            "expected one rival finding, got {}",
            rival.findings.len()
        ));
    };
    assert_eq!(rival_finding.class, ExposureClass::NoStaticPath);
    assert!(rival_finding.related_tests.is_empty());
    let [imported_finding] = imported.findings.as_slice() else {
        return Err(format!(
            "expected one finding, got {}",
            imported.findings.len()
        ));
    };
    assert_eq!(imported_finding.related_tests.len(), 1);
    Ok(())
}

fn route_relation_for(decorator: &str, call: &str) -> Result<bool, String> {
    let owners = extract_owners(
        Path::new("app/items.py"),
        &format!("api = object()\n\n{decorator}\ndef items(payload):\n    return payload\n"),
    );
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    let tests = extract_tests(
        Path::new("tests/test_items.py"),
        &format!(
            "from starlette.testclient import TestClient\nfrom app.items import api\n\ndef test_items():\n    client = TestClient(api)\n    response = client.{call}\n    assert response\n"
        ),
    );
    Ok(related_test_candidates(owner, &tests)
        .iter()
        .any(|candidate| candidate.relation == PythonRelationKind::ApiClientRouteCall))
}

#[test]
fn api_client_route_relation_requires_the_decorator_verb() -> Result<(), String> {
    // Verb decorators relate only to a client call with the same verb.
    assert!(route_relation_for(
        "@api.post(\"/items\")",
        "post(\"/items\")"
    )?);
    assert!(!route_relation_for(
        "@api.post(\"/items\")",
        "get(\"/items\")"
    )?);
    assert!(!route_relation_for(
        "@api.delete(\"/items\")",
        "put(\"/items\")"
    )?);
    // A GET route also serves HEAD.
    assert!(route_relation_for(
        "@api.get(\"/items\")",
        "head(\"/items\")"
    )?);
    assert!(!route_relation_for(
        "@api.get(\"/items\")",
        "post(\"/items\")"
    )?);
    // A literal methods list names the accepted verbs.
    let multi = "@api.route(\"/items\", methods=[\"POST\", \"PUT\"])";
    assert!(route_relation_for(multi, "put(\"/items\")")?);
    assert!(!route_relation_for(multi, "get(\"/items\")")?);
    // A GET route declared through `methods` also serves HEAD.
    assert!(route_relation_for(
        "@api.route(\"/items\", methods=[\"GET\"])",
        "head(\"/items\")"
    )?);
    // A path that contains the word does not hide the real keyword argument.
    let tricky = "@api.route(\"/api/methods/list\", methods=[\"POST\"])";
    assert!(route_relation_for(tricky, "post(\"/api/methods/list\")")?);
    assert!(!route_relation_for(tricky, "get(\"/api/methods/list\")")?);
    // Only the decorator's own `methods` keyword names verbs: another call's
    // `methods=` keyword nested in its arguments is not the route's.
    let nested =
        "@api.api_route(\"/items\", openapi_extra=dict(methods=[\"POST\"]), methods=[\"GET\"])";
    assert!(route_relation_for(nested, "get(\"/items\")")?);
    assert!(!route_relation_for(nested, "post(\"/items\")")?);
    // A comment inside a plain literal list does not make it unknown.
    let commented =
        "@api.api_route(\"/items\", methods=[\n    \"POST\",  # create\n    \"PUT\",\n])";
    assert!(route_relation_for(commented, "put(\"/items\")")?);
    assert!(!route_relation_for(commented, "get(\"/items\")")?);
    // A concatenated list is not a plain literal, so the verb stays unknown
    // rather than being truncated to its first half.
    let joined = "@api.api_route(\"/items\", methods=[\"POST\"] + [\"PUT\"])";
    assert!(route_relation_for(joined, "put(\"/items\")")?);
    assert!(route_relation_for(joined, "get(\"/items\")")?);
    // An unknown verb keeps the path-only relation instead of dropping it.
    assert!(route_relation_for(
        "@api.route(\"/items\")",
        "post(\"/items\")"
    )?);
    assert!(route_relation_for(
        "@api.api_route(\"/items\", methods=VERBS)",
        "get(\"/items\")"
    )?);
    Ok(())
}

#[test]
fn same_name_import_gate_keeps_independent_route_relation() -> Result<(), String> {
    let route = "api = object()\n\n@api.post(\"/checkout\")\ndef quote(payload):\n    return {\"detail\": \"coupon expired\"}\n";
    let rival = "def quote(payload):\n    return payload\n";
    let mut owners: Vec<PythonOwner> = extract_owners(Path::new("app/checkout.py"), route)
        .into_iter()
        .chain(extract_owners(Path::new("pkg/a.py"), rival))
        .filter(|owner| owner.name == "quote")
        .collect();
    super::related_tests::apply_rival_definition_modules(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.file == Path::new("app/checkout.py"))
        .ok_or_else(|| "expected route owner".to_string())?;
    let tests = extract_tests(
        Path::new("tests/test_checkout.py"),
        "from starlette.testclient import TestClient\nfrom app.checkout import api\nfrom pkg.a import quote\n\ndef test_expired():\n    client = TestClient(api)\n    assert quote({}) == {}\n    response = client.post(\"/checkout\", json={})\n    assert response\n",
    );
    let relation = related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation);
    assert_eq!(relation, Some(PythonRelationKind::ApiClientRouteCall));
    Ok(())
}

#[test]
fn same_name_import_gate_leaves_class_owners_alone() -> Result<(), String> {
    // Only free functions are gated: a subclass can run the other module's
    // class under the same name.
    let source = "class Base:\n    pass\n";
    let mut owners: Vec<PythonOwner> = extract_owners(Path::new("pkg/b.py"), source)
        .into_iter()
        .chain(extract_owners(Path::new("pkg/a.py"), source))
        .filter(|owner| owner.name == "Base")
        .collect();
    super::related_tests::apply_rival_definition_modules(&mut owners);
    let owner = owners
        .iter()
        .find(|owner| owner.file == Path::new("pkg/b.py"))
        .ok_or_else(|| "expected class owner".to_string())?;
    assert!(owner.rival_definition_modules.is_empty());
    Ok(())
}

/// Run the diff pipeline over a lone `LIMIT = 10` -> `LIMIT = 12` replacement
/// with `extra` workspace files, optionally listing the test file as changed
/// too, and return the finding's class (#9423).
fn module_constant_pipeline_class(
    label: &str,
    extra: &[(&str, &str)],
    test_also_changed: bool,
) -> Result<ExposureClass, String> {
    let root = unique_tempdir(label)?;
    let write_all = || -> Result<(), String> {
        write_file(
            &root.join("hostile/settings.py"),
            "LIMIT = 12\n\n\ndef over_limit(n):\n    return n > LIMIT\n",
        )?;
        write_file(
            &root.join("tests/test_settings.py"),
            "from hostile.settings import over_limit\n\n\ndef test_it():\n    assert over_limit(11)\n",
        )?;
        for (file, source) in extra {
            write_file(&root.join(file), source)?;
        }
        Ok(())
    };
    let written = write_all();
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: 1,
        new_side_line: 1,
        text: text.to_string(),
    };
    let mut changed_files = vec![ChangedFile {
        path: PathBuf::from("hostile/settings.py"),
        added_lines: vec![line("LIMIT = 12")],
        removed_lines: vec![line("LIMIT = 10")],
    }];
    if test_also_changed {
        changed_files.push(ChangedFile {
            path: PathBuf::from("tests/test_settings.py"),
            added_lines: vec![line("from hostile.settings import over_limit")],
            removed_lines: Vec::new(),
        });
    }
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let result = written.and_then(|()| {
        PythonAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files)
    });
    let cleanup = std::fs::remove_dir_all(&root);
    let result = result?;
    cleanup.map_err(|err| format!("remove_dir_all({}): {err}", root.display()))?;
    match result.findings.as_slice() {
        [finding] => Ok(finding.class.clone()),
        other => Err(format!("expected one finding, got {}", other.len())),
    }
}

#[test]
fn module_constant_edit_credits_through_the_diff_pipeline_only_when_the_workspace_is_quiet()
-> Result<(), String> {
    let reader = (
        "app/main.py",
        "from hostile import settings\n\nprint(settings.LIMIT)\n",
    );
    assert_eq!(
        module_constant_pipeline_class("module-value-read", &[reader], false)?,
        ExposureClass::Exposed
    );
    for (label, file) in [
        (
            "module-value-production-write",
            (
                "app/main.py",
                "import os\nfrom hostile import settings\n\nsettings.LIMIT = int(os.environ['L'])\n",
            ),
        ),
        (
            "module-value-conftest-patch",
            (
                "tests/conftest.py",
                "import pytest\nfrom hostile import settings\n\n\n@pytest.fixture(autouse=True)\ndef big(monkeypatch):\n    monkeypatch.setattr(settings, 'LIMIT', 100)\n",
            ),
        ),
        (
            "module-value-helper-setattr",
            (
                "tests/support.py",
                "from hostile import settings\n\n\ndef bump():\n    setattr(settings, 'LIMIT', 100)\n",
            ),
        ),
    ] {
        assert_ne!(
            module_constant_pipeline_class(label, &[file], false)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    // The diff also edits the test file: its assertion is not a pre-existing oracle.
    assert_ne!(
        module_constant_pipeline_class("module-value-test-edited", &[reader], true)?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// #13706: under pytest prepend import mode a test-local module in a directory
/// ahead on `sys.path` for the test answers a bare import of the same name, so
/// the project module of that name is not the owner for that test.
#[test]
fn test_local_module_shadows_a_bare_owner_import_for_tests_it_precedes() {
    let owner = |file: &str| PythonOwner {
        name: "price".to_string(),
        qualified_name: "price".to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 4,
        owner_kind: Some(OwnerKind::Function),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    let identifies = |files: &[&str], module: &str, test: &str| {
        let files = files.iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut owners = vec![owner("svc/a/src/core.py")];
        super::related_tests::apply_src_module_ambiguity(
            &mut owners,
            files.iter().filter(|file| !is_test_file(file)),
        );
        super::related_tests::apply_test_local_shadows(&mut owners, files.iter());
        let import = PythonImport {
            imported: "price".to_string(),
            alias: "price".to_string(),
            source_module: module.to_string(),
        };
        import_source_module_matches_owner(&import, &owners[0], Path::new(test))
    };
    let test = "svc/a/tests/test_x.py";
    // Positive control: no helper module, the src short name is the owner's.
    assert!(identifies(
        &["svc/a/src/core.py", "svc/a/tests/test_x.py"],
        "core",
        test
    ));
    // A helper in the test's own directory is first on `sys.path`.
    let local = [
        "svc/a/src/core.py",
        "svc/a/tests/core.py",
        "svc/a/tests/test_x.py",
    ];
    assert!(!identifies(&local, "core", test));
    // A helper package of the same name shadows the module too.
    let local_package = [
        "svc/a/src/core.py",
        "svc/a/tests/core/__init__.py",
        "svc/a/tests/test_x.py",
    ];
    assert!(!identifies(&local_package, "core", test));
    // Only the shadowed bare name is lost: the full repository path is not
    // shadowed and stays the owner's.
    assert!(identifies(&local, "svc.a.src.core", test));
    // A helper in another project's test directory is not on this path.
    let elsewhere = [
        "svc/a/src/core.py",
        "svc/b/tests/core.py",
        "svc/a/tests/test_x.py",
    ];
    assert!(identifies(&elsewhere, "core", test));
    // A helper in a tests directory above a non-package test directory is
    // not on its path ...
    let nested = [
        "svc/a/src/core.py",
        "svc/a/tests/core.py",
        "svc/a/tests/unit/test_x.py",
    ];
    assert!(identifies(&nested, "core", "svc/a/tests/unit/test_x.py"));
    // ... and stays off it when the directories between are packages: only
    // the basedir above the package chain (`svc/a`) is inserted, never the
    // package directories themselves.
    let packaged = [
        "svc/a/src/core.py",
        "svc/a/tests/__init__.py",
        "svc/a/tests/core.py",
        "svc/a/tests/unit/__init__.py",
        "svc/a/tests/unit/test_x.py",
    ];
    assert!(identifies(&packaged, "core", "svc/a/tests/unit/test_x.py"));
}

/// #13706: the issue's layout (a project with its own `pyproject.toml`, a
/// project-relative `core` and a helper `tests/core.py`), every import form,
/// and a `conftest.py` whose basedir pytest also puts on `sys.path`.
#[test]
fn test_local_module_shadow_covers_project_names_import_forms_and_conftest_dirs() {
    let owner = |file: &str, name: &str| PythonOwner {
        name: name.to_string(),
        qualified_name: name.to_string(),
        file: PathBuf::from(file),
        start_line: 1,
        end_line: 4,
        owner_kind: Some(OwnerKind::Function),
        decorators: Vec::new(),
        imports: Default::default(),
        cli_receiver_names: Vec::new(),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        constant_reexport_modules: Default::default(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    };
    // All forms of `core` imported by `test`; true when the owner at
    // `owner_file` stays the owner.
    let identifies = |files: &[&str], owner_file: &str, test: &str| {
        let files = files.iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut owners = vec![owner(owner_file, "limit")];
        super::related_tests::apply_src_module_ambiguity(
            &mut owners,
            files.iter().filter(|file| !is_test_file(file)),
        );
        super::related_tests::apply_project_module_names(
            &mut owners,
            files.iter().filter(|file| !is_test_file(file)),
            |path| files.iter().any(|file| file == path),
        );
        super::related_tests::apply_test_local_shadows(&mut owners, files.iter());
        let from = |module: &str| PythonImport {
            imported: "limit".to_string(),
            alias: "limit".to_string(),
            source_module: module.to_string(),
        };
        let bare = PythonImport {
            imported: "core".to_string(),
            alias: "core".to_string(),
            source_module: String::new(),
        };
        let from_form =
            import_source_module_matches_owner(&from("core"), &owners[0], Path::new(test));
        let dotted_form =
            import_source_module_matches_owner(&from("core.sub"), &owners[0], Path::new(test));
        let plain_form =
            super::related_tests::imported_module_matches_owner(&bare, &owners[0], Path::new(test));
        (from_form, dotted_form, plain_form)
    };
    let test = "svc/a/tests/test_x.py";
    // The issue's layout: `core` is the project-relative name of
    // `svc/a/core.py`. Control without the helper identifies the owner.
    let project = ["svc/a/pyproject.toml", "svc/a/core.py", test];
    assert!(identifies(&project, "svc/a/core.py", test).0);
    assert!(identifies(&project, "svc/a/core.py", test).2);
    // With `svc/a/tests/core.py` the bare `from core import limit` and
    // `import core` name the helper.
    let shadowed = [
        "svc/a/pyproject.toml",
        "svc/a/core.py",
        "svc/a/tests/core.py",
        test,
    ];
    let (from_form, _, plain_form) = identifies(&shadowed, "svc/a/core.py", test);
    assert!(!from_form);
    assert!(!plain_form);
    // A dotted `from core.sub import limit` is shadowed by the same helper;
    // the control without it identifies the submodule owner.
    let sub = ["svc/a/pyproject.toml", "svc/a/core/sub.py", test];
    assert!(identifies(&sub, "svc/a/core/sub.py", test).1);
    let sub_shadowed = [
        "svc/a/pyproject.toml",
        "svc/a/core/sub.py",
        "svc/a/tests/core.py",
        test,
    ];
    assert!(!identifies(&sub_shadowed, "svc/a/core/sub.py", test).1);
    // A helper beside a test directory that is not `tests/` still shadows
    // (`e2e/core.py` is not test-flagged by name).
    let e2e = [
        "svc/a/pyproject.toml",
        "svc/a/core.py",
        "svc/a/e2e/core.py",
        "svc/a/e2e/test_x.py",
    ];
    assert!(!identifies(&e2e, "svc/a/core.py", "svc/a/e2e/test_x.py").0);
    // A collected conftest inserts its basedir: the helper is ahead for a
    // test in a non-package subdirectory only when `tests/conftest.py` exists.
    let nested = [
        "svc/a/pyproject.toml",
        "svc/a/core.py",
        "svc/a/tests/core.py",
        "svc/a/tests/unit/test_x.py",
    ];
    let unit = "svc/a/tests/unit/test_x.py";
    assert!(identifies(&nested, "svc/a/core.py", unit).0);
    // #14083 A5: a module pytest collects in `tests` inserts that basedir too,
    // ahead of the subdirectory's own import (checked under pytest 9.2: a run
    // of the whole tree resolves `core` in `unit/test_x.py` to the helper,
    // while a run of `tests/unit` alone reaches the project module).
    let with_collected = [
        "svc/a/pyproject.toml",
        "svc/a/core.py",
        "svc/a/tests/core.py",
        "svc/a/tests/test_a.py",
        "svc/a/tests/unit/test_x.py",
    ];
    assert!(!identifies(&with_collected, "svc/a/core.py", unit).0);
    // A helper module pytest does not collect (`tests/helpers.py`, under a
    // `tests` directory) inserts nothing: the layout stays identifying.
    let uncollected = [
        "svc/a/pyproject.toml",
        "svc/a/core.py",
        "svc/a/tests/core.py",
        "svc/a/tests/helpers.py",
        "svc/a/tests/unit/test_x.py",
    ];
    assert!(identifies(&uncollected, "svc/a/core.py", unit).0);
    // A collected test module above the test's own project root belongs to
    // the outer project's run, not to `svc/a`'s: the nested project's tests
    // keep their credit (`svc/test_health.py` beside the outer `svc/core.py`).
    let nested_project = [
        "svc/pyproject.toml",
        "svc/core.py",
        "svc/test_health.py",
        "svc/a/pyproject.toml",
        "svc/a/core.py",
        "svc/a/tests/test_core.py",
    ];
    assert!(identifies(&nested_project, "svc/a/core.py", "svc/a/tests/test_core.py").0);
    // The project root itself is inside the project: a collected module in
    // `svc/a` puts `svc/a` on the path, where the owner lives anyway.
    let at_root = [
        "svc/a/pyproject.toml",
        "svc/a/core.py",
        "svc/a/test_root.py",
        "svc/a/tests/core.py",
        "svc/a/tests/unit/test_x.py",
    ];
    assert!(identifies(&at_root, "svc/a/core.py", unit).0);
    let with_conftest = [
        "svc/a/pyproject.toml",
        "svc/a/core.py",
        "svc/a/tests/core.py",
        "svc/a/tests/conftest.py",
        "svc/a/tests/unit/test_x.py",
    ];
    assert!(!identifies(&with_conftest, "svc/a/core.py", unit).0);
    // Package directories are never inserted, only the basedir above them:
    // a `tests` package holding `core.py` does not shadow the root `core.py` ...
    let tests_package = [
        "pyproject.toml",
        "core.py",
        "tests/__init__.py",
        "tests/core.py",
        "tests/test_x.py",
    ];
    let (from_form, _, plain_form) = identifies(&tests_package, "core.py", "tests/test_x.py");
    assert!(from_form);
    assert!(plain_form);
    // ... while the same helper in a non-package `tests` directory does.
    let tests_plain = [
        "pyproject.toml",
        "core.py",
        "tests/core.py",
        "tests/test_x.py",
    ];
    let (from_form, _, plain_form) = identifies(&tests_plain, "core.py", "tests/test_x.py");
    assert!(!from_form);
    assert!(!plain_form);
}
