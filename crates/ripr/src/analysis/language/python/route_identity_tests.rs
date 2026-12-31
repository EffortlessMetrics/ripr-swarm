#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Request-client identity for `ApiClientRouteCall`: the application the
//! client targets, the whole request path and receiver aliases (#10110).

use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWN_APP: &str = "from fastapi import FastAPI\n\napp = FastAPI()\n\n@app.get(\"/items\")\ndef items():\n    return []\n";

/// Whether the test in `tests/test_items.py` relates to the `items` route
/// owner defined in `route_file` by an API client route call whose application
/// is identified as the owner's own (oracle-eligible).
fn related(route_file: &str, route_source: &str, test_source: &str) -> Result<bool, String> {
    Ok(route_relation(route_file, route_source, test_source)?
        == Some(PythonRelationKind::ApiClientRouteCall))
}

/// Whether the test reaches the route through any client call, identified or
/// not: the request, receiver and path matched.
fn reached(route_file: &str, route_source: &str, test_source: &str) -> Result<bool, String> {
    Ok(
        route_relation(route_file, route_source, test_source)?.is_some_and(|relation| {
            matches!(
                relation,
                PythonRelationKind::ApiClientRouteCall
                    | PythonRelationKind::ApiClientRouteUnidentifiedApp
            )
        }),
    )
}

fn route_relation(
    route_file: &str,
    route_source: &str,
    test_source: &str,
) -> Result<Option<PythonRelationKind>, String> {
    let owners = extract_owners(Path::new(route_file), route_source);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    let tests = extract_tests(Path::new("tests/test_items.py"), test_source);
    Ok(related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation))
}

#[test]
fn a_client_over_the_owners_own_app_relates() -> Result<(), String> {
    let test = "from starlette.testclient import TestClient\nfrom app.a import app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\").json() == []\n";
    assert!(related("app/a.py", OWN_APP, test)?);
    Ok(())
}

#[test]
fn a_client_over_a_same_named_app_in_another_module_does_not_relate() -> Result<(), String> {
    // Both modules define `app` and `GET /items`; the client targets b's.
    let test = "from starlette.testclient import TestClient\nfrom app.b import app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\").json() == []\n";
    assert!(!related("app/a.py", OWN_APP, test)?);
    // `app=` keyword and an import alias name the same application.
    let keyword = "from starlette.testclient import TestClient\nfrom app.b import app as other\n\ndef test_items():\n    client = TestClient(app=other)\n    assert client.get(\"/items\").json() == []\n";
    assert!(!related("app/a.py", OWN_APP, keyword)?);
    Ok(())
}

#[test]
fn an_unidentified_client_reaches_the_route_without_oracle_credit() -> Result<(), String> {
    // A fixture the adapter cannot read, a factory-built app and a router the
    // application includes under another name reach the route, but nothing
    // establishes the application: reach evidence only, never an oracle.
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    let fixture = "def test_items(client):\n    assert client.get(\"/items\").json() == []\n";
    assert_eq!(route_relation("app/a.py", OWN_APP, fixture)?, unidentified);
    let local = "from starlette.testclient import TestClient\n\ndef test_items():\n    client = TestClient(make_app())\n    assert client.get(\"/items\").json() == []\n";
    assert_eq!(route_relation("app/a.py", OWN_APP, local)?, unidentified);
    let router = "from fastapi import APIRouter\n\nrouter = APIRouter()\n\n@router.get(\"/items\")\ndef items():\n    return []\n";
    let included = "from starlette.testclient import TestClient\nfrom app.main import app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\").json() == []\n";
    assert_eq!(
        route_relation("app/routes.py", router, included)?,
        unidentified
    );
    assert!(!PythonRelationKind::ApiClientRouteUnidentifiedApp.uses_oracle());
    // The identified form of the same call keeps the oracle relation.
    let own = "from starlette.testclient import TestClient\nfrom app.a import app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\").json() == []\n";
    assert!(related("app/a.py", OWN_APP, own)?);
    Ok(())
}

#[test]
fn a_compound_request_path_is_not_the_route_literal() -> Result<(), String> {
    for call in [
        "client.get(\"/items\" + \"/different\")",
        "client.get(\"/items\" \"/different\")",
        "client.get(\"/items/%s\" % item_id)",
        "client.get(\"/items\".format(1))",
        "client.get(\"/items\" if flag else \"/other\")",
    ] {
        let test = format!("def test_items(client):\n    assert {call}\n");
        assert!(!reached("app/a.py", OWN_APP, &test)?, "{call}");
    }
    // The literal followed by more arguments is still the whole path.
    let test = "def test_items(client):\n    assert client.get(\"/items\", params={\"q\": 1})\n";
    assert!(reached("app/a.py", OWN_APP, test)?);
    // A compound path in the decorator is not a static route either.
    let compound =
        "app = object()\n\n@app.get(\"/items\" + \"/more\")\ndef items():\n    return []\n";
    let test = "def test_items(client):\n    assert client.get(\"/items\")\n";
    assert!(!reached("app/a.py", compound, test)?);
    Ok(())
}

#[test]
fn a_single_assignment_receiver_alias_relates() -> Result<(), String> {
    let alias =
        "def test_items(client):\n    api_client = client\n    assert api_client.get(\"/items\")\n";
    assert!(reached("app/a.py", OWN_APP, alias)?);
    let built = "from starlette.testclient import TestClient\nfrom app.a import app\n\ndef test_items():\n    http = TestClient(app)\n    assert http.get(\"/items\")\n";
    assert!(reached("app/a.py", OWN_APP, built)?);
    // An alias of a client over a rival app is withheld like the client.
    let rival = "from starlette.testclient import TestClient\nfrom app.b import app\n\ndef test_items():\n    client = TestClient(app)\n    api = client\n    assert api.get(\"/items\")\n";
    assert!(!reached("app/a.py", OWN_APP, rival)?);
    Ok(())
}

#[test]
fn an_unrelated_or_rebound_receiver_does_not_relate() -> Result<(), String> {
    // A name never bound to a client is not one.
    let other = "def test_items(client):\n    store = Store()\n    assert store.get(\"/items\")\n";
    assert!(!reached("app/a.py", OWN_APP, other)?);
    // A name assigned twice may point anywhere by the call.
    let rebound = "def test_items(client):\n    api = client\n    api = Store()\n    assert api.get(\"/items\")\n";
    assert!(!reached("app/a.py", OWN_APP, rebound)?);
    Ok(())
}

#[test]
fn the_verb_narrowing_still_applies_through_an_alias() -> Result<(), String> {
    let post = "from fastapi import FastAPI\n\napp = FastAPI()\n\n@app.post(\"/items\")\ndef items():\n    return []\n";
    let test = "def test_items(client):\n    api = client\n    assert api.get(\"/items\")\n";
    assert!(!reached("app/a.py", post, test)?);
    Ok(())
}

#[test]
fn a_shared_app_imported_by_owner_and_test_relates() -> Result<(), String> {
    // The owner's file imports the application it decorates with; the test
    // imports the same name from the same module, so it is one object.
    let routes = "from app.main import app\n\n@app.get(\"/items\")\ndef items():\n    return []\n";
    let test = "from starlette.testclient import TestClient\nfrom app.main import app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\")\n";
    assert!(related("app/routes.py", routes, test)?);
    // The same owner against an application from yet another module is a rival.
    let other = "from starlette.testclient import TestClient\nfrom app.other import app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\")\n";
    assert!(!related("app/routes.py", routes, other)?);
    Ok(())
}

#[test]
fn a_package_that_re_exports_the_owners_app_relates() -> Result<(), String> {
    // `pkg/main.py` defines `app`; the test imports it from the package.
    let test = "from starlette.testclient import TestClient\nfrom pkg import app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\")\n";
    assert!(related("pkg/main.py", OWN_APP, test)?);
    // A sibling package is not a parent of the owner's module.
    let sibling = "from starlette.testclient import TestClient\nfrom other import app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\")\n";
    assert!(!related("pkg/main.py", OWN_APP, sibling)?);
    Ok(())
}

#[test]
fn a_with_bound_client_over_a_rival_app_does_not_relate() -> Result<(), String> {
    let rival = "from starlette.testclient import TestClient\nfrom app.b import app\n\ndef test_items():\n    with TestClient(app) as client:\n        assert client.get(\"/items\")\n";
    assert!(!related("app/a.py", OWN_APP, rival)?);
    let own = "from starlette.testclient import TestClient\nfrom app.a import app\n\ndef test_items():\n    with TestClient(app) as http:\n        assert http.get(\"/items\")\n";
    assert!(related("app/a.py", OWN_APP, own)?);
    Ok(())
}

#[test]
fn an_async_client_is_a_route_client_only_over_an_application() -> Result<(), String> {
    let external = "from httpx import AsyncClient\n\nasync def test_items():\n    http = AsyncClient(base_url=\"https://payments.example\")\n    assert await http.get(\"/items\")\n";
    assert!(!related("app/a.py", OWN_APP, external)?);
    let over_app = "from httpx import AsyncClient\nfrom app.a import app\n\nasync def test_items():\n    http = AsyncClient(app=app, base_url=\"http://test\")\n    assert await http.get(\"/items\")\n";
    assert!(related("app/a.py", OWN_APP, over_app)?);
    let rival = "from httpx import AsyncClient\nfrom app.b import app\n\nasync def test_items():\n    http = AsyncClient(base_url=\"http://test\", app=app)\n    assert await http.get(\"/items\")\n";
    assert!(!related("app/a.py", OWN_APP, rival)?);
    Ok(())
}

#[test]
fn a_response_is_not_a_client_receiver() -> Result<(), String> {
    let test = "from starlette.testclient import TestClient\nfrom app.a import app\n\ndef test_items():\n    reply = TestClient(app).get(\"/other\")\n    assert reply.get(\"/items\")\n";
    assert!(!related("app/a.py", OWN_APP, test)?);
    Ok(())
}

#[test]
fn a_client_rebound_before_the_call_is_not_identified_by_its_first_binding() -> Result<(), String> {
    // `client` is constructed over a rival app, then reassigned; the first
    // binding no longer decides, so the relation stays unidentified.
    let test = "from starlette.testclient import TestClient\nfrom app.b import app\n\ndef test_items(make):\n    client = TestClient(app)\n    client = make()\n    assert client.get(\"/items\")\n";
    assert!(reached("app/a.py", OWN_APP, test)?);
    Ok(())
}

#[test]
fn mixed_route_decorators_keep_their_own_receiver_and_path() -> Result<(), String> {
    // One handler registered on two receivers with different paths; each
    // path is judged against its own decorator's receiver.
    let routes = "from app.a import app, ops_app\n\n@app.get(\"/items\")\n@ops_app.get(\"/admin/items\")\ndef items():\n    return []\n";
    let ops_app = "from starlette.testclient import TestClient\nfrom app.a import ops_app\n\ndef test_items():\n    client = TestClient(ops_app)\n    assert client.get(\"/admin/items\")\n";
    assert!(reached("app/routes.py", routes, ops_app)?);
    let rival_on_ops_app_path = "from starlette.testclient import TestClient\nfrom app.b import ops_app\n\ndef test_items():\n    client = TestClient(ops_app)\n    assert client.get(\"/admin/items\")\n";
    assert!(!reached("app/routes.py", routes, rival_on_ops_app_path)?);
    // The other receiver's path is still not withheld by an unrelated `ops_app`.
    let app_path = "from starlette.testclient import TestClient\nfrom app.b import ops_app\n\ndef test_items():\n    client = TestClient(ops_app)\n    assert client.get(\"/items\")\n";
    assert!(reached("app/routes.py", routes, app_path)?);
    Ok(())
}

#[test]
fn a_comment_after_the_path_literal_keeps_the_route() -> Result<(), String> {
    let routes =
        "app = object()\n\n@app.get(\"/items\"  # listing\n)\ndef items():\n    return []\n";
    let test = "def test_items(client):\n    assert client.get(\"/items\"  # list\n    )\n";
    assert!(reached("app/a.py", routes, test)?);
    Ok(())
}

const RIVAL_HEAD: &str = "from starlette.testclient import TestClient\nfrom app.b import app as other\nfrom app.a import app\n\ndef test_items():\n";

fn rival_and_own(body: &str) -> Result<(bool, bool), String> {
    let rival = format!("{RIVAL_HEAD}{body}").replace("APP", "other");
    let own = format!("{RIVAL_HEAD}{body}").replace("APP", "app");
    Ok((
        related("app/a.py", OWN_APP, &rival)?,
        related("app/a.py", OWN_APP, &own)?,
    ))
}

#[test]
fn keyword_spacing_and_wrapped_constructions_still_withhold_a_rival() -> Result<(), String> {
    for client in [
        "    client = TestClient(app = APP)\n",
        "    client = TestClient(\n        app=APP,\n    )\n",
        "    client = TestClient(\n        app = APP  # under test\n    )\n",
    ] {
        let body = format!("{client}    assert client.get(\"/items\")\n");
        assert_eq!(rival_and_own(&body)?, (false, true), "{client}");
    }
    Ok(())
}

#[test]
fn a_long_alias_chain_keeps_the_rival_check() -> Result<(), String> {
    for links in 1..=5usize {
        let mut body = String::from("    client = TestClient(APP)\n");
        let mut previous = "client".to_string();
        for link in 0..links {
            body.push_str(&format!("    c{link} = {previous}\n"));
            previous = format!("c{link}");
        }
        body.push_str(&format!("    assert {previous}.get(\"/items\")\n"));
        assert_eq!(rival_and_own(&body)?, (false, true), "{links} links");
    }
    Ok(())
}

#[test]
fn an_annotated_rebinding_does_not_leave_the_alias_a_client() -> Result<(), String> {
    let test = "def test_items(client):\n    api = client\n    api: object = Store()\n    assert api.get(\"/items\")\n";
    assert!(!reached("app/a.py", OWN_APP, test)?);
    // An annotation on the single binding keeps it a client alias.
    let kept =
        "def test_items(client):\n    api: object = client\n    assert api.get(\"/items\")\n";
    assert!(reached("app/a.py", OWN_APP, kept)?);
    Ok(())
}

#[test]
fn a_one_line_suite_rebinding_withdraws_the_alias_like_its_multi_line_form() -> Result<(), String> {
    let one_line = "def test_items(client):\n    api = client\n    if True: api = Store()\n    assert api.get(\"/items\")\n";
    let multi_line = "def test_items(client):\n    api = client\n    if True:\n        api = Store()\n    assert api.get(\"/items\")\n";
    let else_line = "def test_items(client):\n    api = client\n    if flag:\n        pass\n    else: api = Store()\n    assert api.get(\"/items\")\n";
    let untouched = "def test_items(client):\n    api = client\n    if True: other = Store()\n    assert api.get(\"/items\")\n";
    assert!(!reached("app/a.py", OWN_APP, one_line)?);
    assert!(!reached("app/a.py", OWN_APP, multi_line)?);
    assert!(!reached("app/a.py", OWN_APP, else_line)?);
    assert!(reached("app/a.py", OWN_APP, untouched)?);
    Ok(())
}

#[test]
fn a_different_symbol_from_the_owners_shared_module_does_not_relate() -> Result<(), String> {
    let owner = "from common import app\n\n@app.get(\"/items\")\ndef items():\n    return []\n";
    let same = "from starlette.testclient import TestClient\nfrom common import app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\")\n";
    assert!(related("app/a.py", owner, same)?);
    let other = "from starlette.testclient import TestClient\nfrom common import other_app as app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\")\n";
    assert!(!related("app/a.py", owner, other)?);
    Ok(())
}

#[test]
fn a_different_symbol_from_the_owners_own_module_does_not_relate() -> Result<(), String> {
    let other = "from starlette.testclient import TestClient\nfrom app.a import other_app as app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\")\n";
    assert!(!related("app/a.py", OWN_APP, other)?);
    Ok(())
}

/// The relation of `tests/test_items.py` to the `items` owner in `app/a.py`
/// when the client comes from a `tests/conftest.py` fixture.
fn fixture_relation(conftest: &str) -> Result<Option<PythonRelationKind>, String> {
    fixture_relation_for(
        conftest,
        "def test_items(client):\n    assert client.get(\"/items\").json() == []\n",
    )
}

/// [`fixture_relation`] with the test module's source named.
fn fixture_relation_for(conftest: &str, test: &str) -> Result<Option<PythonRelationKind>, String> {
    let (owners, tests) = super::fixtures_tests::workspace(&[
        ("app/a.py", OWN_APP),
        ("tests/conftest.py", conftest),
        ("tests/test_items.py", test),
    ]);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    Ok(related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation))
}

const CLIENT_IMPORTS: &str = "import pytest\nfrom starlette.testclient import TestClient\n";

#[test]
fn named_fixture_relates_only_the_matching_request_to_its_app() -> Result<(), String> {
    let use_client =
        "def test_stock(api_client):\n    assert api_client.get(\"/items\").json() == []\n";
    let fixture = |module: &str, exit: &str| {
        format!(
            "{CLIENT_IMPORTS}from {module} import app\n\n@pytest.fixture\ndef api_client():\n    {exit}\n"
        )
    };
    let own = fixture("app.a", "return TestClient(app)");
    let identified = Some(PythonRelationKind::ApiClientRouteCall);
    assert_eq!(fixture_relation_for(&own, use_client)?, identified);
    assert_eq!(
        fixture_relation_for(&fixture("app.a", "yield TestClient(app)"), use_client)?,
        identified
    );
    for conftest in [
        fixture("app.b", "return TestClient(app)"),
        fixture("app.a", "return {}"),
        fixture("app.a", "return Store()"),
        String::new(),
    ] {
        assert_eq!(fixture_relation_for(&conftest, use_client)?, None);
    }
    for unrelated in [
        use_client.replace("/items", "/outside"),
        use_client.replace(".get(", ".post("),
        "def test_stock(api_client):\n    assert all(api_client.get(\"/items\") for api_client in stores)\n".into(),
        "def test_stock(api_client):\n    assert (lambda api_client: api_client.get(\"/items\"))(Store())\n".into(),
        use_client.replace("    assert", "    api_client = Store()\n    assert"),
    ] {
        assert_eq!(fixture_relation_for(&own, &unrelated)?, None);
    }
    let shadowed = format!("from helpers import api_client\n\n{use_client}");
    assert_eq!(fixture_relation_for(&own, &shadowed)?, None);
    let nested = own.replace("def api_client()", "def api_client(app)");
    assert_eq!(fixture_relation_for(&nested, use_client)?, None);
    let local = format!("{own}\n{use_client}");
    assert_eq!(fixture_relation_for("", &local)?, identified);
    // Preserve the pre-existing unidentified reach of a conventional client.
    let store = fixture("app.a", "return {}").replace("def api_client", "def client");
    assert_eq!(
        fixture_relation(&store)?,
        Some(PythonRelationKind::ApiClientRouteUnidentifiedApp)
    );
    Ok(())
}

#[test]
fn a_conftest_client_fixture_over_the_owners_app_is_identified() -> Result<(), String> {
    let identified = Some(PythonRelationKind::ApiClientRouteCall);
    let returned = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef client():\n    return TestClient(app)\n"
    );
    assert_eq!(fixture_relation(&returned)?, identified);
    let yielded = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef client():\n    with TestClient(app) as http:\n        yield http\n"
    );
    assert_eq!(fixture_relation(&yielded)?, identified);
    let bound = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef client():\n    http = TestClient(app)\n    yield http\n"
    );
    assert_eq!(fixture_relation(&bound)?, identified);
    Ok(())
}

#[test]
fn a_conftest_client_fixture_over_a_rival_app_does_not_relate() -> Result<(), String> {
    let rival = format!(
        "{CLIENT_IMPORTS}from app.b import app\n\n@pytest.fixture\ndef client():\n    return TestClient(app)\n"
    );
    assert_eq!(fixture_relation(&rival)?, None);
    let other_symbol = format!(
        "{CLIENT_IMPORTS}from app.a import other_app as app\n\n@pytest.fixture\ndef client():\n    return TestClient(app)\n"
    );
    assert_eq!(fixture_relation(&other_symbol)?, None);
    Ok(())
}

#[test]
fn an_unreadable_client_fixture_reaches_the_route_without_oracle_credit() -> Result<(), String> {
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    // A factory-built application.
    let factory = format!(
        "{CLIENT_IMPORTS}from app.factory import make_app\n\n@pytest.fixture\ndef client():\n    return TestClient(make_app())\n"
    );
    assert_eq!(fixture_relation(&factory)?, unidentified);
    // A client fixture that builds on another fixture.
    let nested = format!(
        "{CLIENT_IMPORTS}\n@pytest.fixture\ndef client(app):\n    return TestClient(app)\n"
    );
    assert_eq!(fixture_relation(&nested)?, unidentified);
    // A one-line compound suite is still an exit over a different application.
    let one_line = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other_app\n\n@pytest.fixture\ndef client(request):\n    if request.param: return TestClient(other_app)\n    return TestClient(app)\n"
    );
    assert_eq!(fixture_relation(&one_line)?, unidentified);
    let semicolon = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other_app\n\n@pytest.fixture\ndef client(request):\n    if request.param:\n        x = 1; return TestClient(other_app)\n    return TestClient(app)\n"
    );
    assert_eq!(fixture_relation(&semicolon)?, unidentified);
    // Two exits over different applications.
    let split = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other\n\n@pytest.fixture\ndef client(request):\n    if request.param:\n        return TestClient(app)\n    return TestClient(other)\n"
    );
    assert_eq!(fixture_relation(&split)?, unidentified);
    // No fixture definition at all: the parameter is supplied by something
    // the adapter cannot see (a plugin or a conftest outside the workspace).
    let (owners, tests) = super::fixtures_tests::workspace(&[
        ("app/a.py", OWN_APP),
        (
            "tests/test_items.py",
            "def test_items(client):\n    assert client.get(\"/items\")\n",
        ),
    ]);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    assert_eq!(
        related_test_candidates(owner, &tests)
            .first()
            .map(|candidate| candidate.relation),
        unidentified
    );
    Ok(())
}

#[test]
fn a_nested_fixture_client_over_the_owners_app_is_identified() -> Result<(), String> {
    // #14141 repro: client(invoice_app) where invoice_app returns the owner's app.
    let nested = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(
        fixture_relation(&nested)?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    Ok(())
}

#[test]
fn a_nested_fixture_client_over_a_rival_app_does_not_relate() -> Result<(), String> {
    let rival = format!(
        "{CLIENT_IMPORTS}from app.b import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&rival)?, None);
    Ok(())
}

#[test]
fn a_two_hop_nested_fixture_client_is_identified() -> Result<(), String> {
    let two_hop = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef base_app():\n    return app\n\n@pytest.fixture\ndef items_app(base_app):\n    return base_app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(
        fixture_relation(&two_hop)?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    Ok(())
}

#[test]
fn nested_fixture_chains_that_cannot_be_read_stay_unidentified() -> Result<(), String> {
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    // A fixture with two different returns.
    let two_returns = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other\n\n@pytest.fixture\ndef items_app(request):\n    if request.param:\n        return app\n    return other\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&two_returns)?, unidentified);
    // A fixture parameter rebound in the fixture body.
    let rebound = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    items_app = make_app()\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&rebound)?, unidentified);
    // An intermediate parameter rebound in its own body.
    let rebound_mid = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef base_app():\n    return app\n\n@pytest.fixture\ndef items_app(base_app):\n    base_app = make_app()\n    return base_app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&rebound_mid)?, unidentified);
    // A chain longer than the cap (4 hops): client -> f1 -> f2 -> f3 -> f4 -> f5 -> app.
    let mut long = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef f5():\n    return app\n"
    );
    for (name, param) in [("f4", "f5"), ("f3", "f4"), ("f2", "f3"), ("f1", "f2")] {
        long.push_str(&format!(
            "\n@pytest.fixture\ndef {name}({param}):\n    return {param}\n"
        ));
    }
    long.push_str("\n@pytest.fixture\ndef client(f1):\n    return TestClient(f1)\n");
    assert_eq!(fixture_relation(&long)?, unidentified);
    Ok(())
}

/// The relation of the `test_items` test in `tests/test_items.py` to the
/// `items` owner in `app/a.py` for an explicit multi-file workspace.
fn workspace_relation(files: &[(&str, &str)]) -> Result<Option<PythonRelationKind>, String> {
    let (owners, tests) = super::fixtures_tests::workspace(files);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    Ok(related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation))
}

#[test]
fn a_test_module_app_override_wins_over_the_conftest_app_fixture() -> Result<(), String> {
    // pytest resolves a fixture dependency from the requesting test's
    // scope, so a test-module override replaces the conftest definition
    // a shared client fixture names.
    let conftest = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    let test = "import pytest\nfrom app.b import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\ndef test_items(client):\n    assert client.get(\"/items\").json() == []\n";
    assert_eq!(
        workspace_relation(&[
            ("app/a.py", OWN_APP),
            ("tests/conftest.py", &conftest),
            ("tests/test_items.py", test),
        ])?,
        None
    );
    // The same override returning the owner's application identifies it,
    // while the conftest definition alone points at the rival.
    let test = "import pytest\nfrom app.a import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\ndef test_items(client):\n    assert client.get(\"/items\").json() == []\n";
    let conftest = format!(
        "{CLIENT_IMPORTS}from app.b import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(
        workspace_relation(&[
            ("app/a.py", OWN_APP),
            ("tests/conftest.py", &conftest),
            ("tests/test_items.py", test),
        ])?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    Ok(())
}

#[test]
fn a_directly_parametrized_app_dependency_is_not_followed_to_its_fixture() -> Result<(), String> {
    let conftest = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    // A direct parametrize supplies the dependency itself, so the
    // application fixture never runs and its import identifies nothing.
    let direct = "import pytest\n\n@pytest.mark.parametrize(\"items_app\", [object()])\ndef test_items(client):\n    assert client.get(\"/items\").json() == []\n";
    assert_eq!(
        workspace_relation(&[
            ("app/a.py", OWN_APP),
            ("tests/conftest.py", &conftest),
            ("tests/test_items.py", direct),
        ])?,
        Some(PythonRelationKind::ApiClientRouteUnidentifiedApp)
    );
    // `indirect=True` routes the value through the fixture instead, so
    // the ordinary chain still identifies the owner's application.
    let indirect = "import pytest\n\n@pytest.mark.parametrize(\"items_app\", [object()], indirect=True)\ndef test_items(client):\n    assert client.get(\"/items\").json() == []\n";
    assert_eq!(
        workspace_relation(&[
            ("app/a.py", OWN_APP),
            ("tests/conftest.py", &conftest),
            ("tests/test_items.py", indirect),
        ])?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    Ok(())
}

#[test]
fn a_defaulted_app_parameter_is_not_a_fixture_request() -> Result<(), String> {
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    // pytest leaves a defaulted client parameter at its default, so the
    // same-named fixture returning the owner's application never runs.
    let root_default = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other_app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(items_app=other_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&root_default)?, unidentified);
    // The same holds for a defaulted parameter on an intermediate fixture.
    let mid_default = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other_app\n\n@pytest.fixture\ndef base_app():\n    return app\n\n@pytest.fixture\ndef items_app(base_app=other_app):\n    return base_app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&mid_default)?, unidentified);
    Ok(())
}

#[test]
fn a_positional_only_app_parameter_is_not_a_fixture_request() -> Result<(), String> {
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    // pytest's fixture argument reader skips positional-only parameters, so a
    // client fixture declared `def client(items_app, /)` never has that
    // fixture injected and supplies no application.
    let root_posonly = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(items_app, /):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&root_posonly)?, unidentified);
    // The same holds for a positional-only parameter at an intermediate hop.
    let mid_posonly = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef base_app():\n    return app\n\n@pytest.fixture\ndef items_app(base_app, /):\n    return base_app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&mid_posonly)?, unidentified);
    // A keyword-only parameter is injected like an ordinary one.
    let keyword_only = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(*, items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(
        fixture_relation(&keyword_only)?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    Ok(())
}

#[test]
fn an_exit_the_reader_cannot_use_fails_the_chain_closed() -> Result<(), String> {
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    // An early bare return supplies no application on that path.
    let bare = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef items_app(request):\n    if request.param:\n        return\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&bare)?, unidentified);
    // A tab-separated rival return is an exit like any other spelling.
    let tabbed = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other\n\n@pytest.fixture\ndef items_app(request):\n    if request.param:\n        return\tother\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&tabbed)?, unidentified);
    // A bare exit in the client fixture itself supplies no client there.
    let bare_client = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef client(request):\n    if request.param:\n        return\n    return TestClient(app)\n"
    );
    assert_eq!(fixture_relation(&bare_client)?, unidentified);
    Ok(())
}

/// #14141 review: Python parses `return[other]` as an exit. A reader that
/// required whitespace after the keyword skipped such an exit and read a
/// later plain `return app` as the only one, so the client was given an
/// application its fixture does not always supply. Any exit the reader cannot
/// use now fails the chain closed, whatever follows the keyword.
#[test]
fn an_exit_whose_value_starts_with_punctuation_fails_the_chain_closed() -> Result<(), String> {
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    for (label, items_app) in [
        (
            "a list",
            "def items_app(flag, other):\n    if flag: return[other]\n    return app\n",
        ),
        (
            "a dict",
            "def items_app(flag, other):\n    if flag: return{0: other}\n    return app\n",
        ),
        (
            "a signed value",
            "def items_app(flag, other):\n    if flag: return+other\n    return app\n",
        ),
        (
            "a yield of a list",
            "def items_app(flag, other):\n    if flag: yield[other]\n    yield app\n",
        ),
    ] {
        let source = format!(
            "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\n{items_app}\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
        );
        assert_eq!(fixture_relation(&source)?, unidentified, "{label}");
    }
    // Identifier boundary: a name that merely starts with the keyword is
    // not an exit, so the plain return is still the only one.
    let named = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef items_app():\n    returns = 1\n    yielded = returns\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(
        fixture_relation(&named)?,
        Some(PythonRelationKind::ApiClientRouteCall),
        "a name that starts with the keyword is not an exit"
    );
    Ok(())
}

/// #14141 review: Python allows a parenthesized `yield`, `held = (yield
/// other)`. An exit reader that looked for the keyword only after a colon or
/// whitespace skipped it, so a later plain `yield app` read as the only exit.
#[test]
fn a_parenthesized_yield_counts_as_an_exit() -> Result<(), String> {
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    let assigned = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other\n\n@pytest.fixture\ndef items_app(request):\n    if request.param:\n        held = (yield other)\n    yield app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&assigned)?, unidentified);
    let bare = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other\n\n@pytest.fixture\ndef items_app(request):\n    if request.param:\n        (yield other)\n    yield app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&bare)?, unidentified);
    Ok(())
}

/// #14141 review: pytest injects a fixture only into a required
/// positional-or-keyword or keyword-only parameter of the test. A test
/// declared with the client positional-only, or with a client of its own as
/// the default, takes no fixture, so the chain is not walked for it.
#[test]
fn a_test_parameter_pytest_does_not_inject_does_not_start_the_chain() -> Result<(), String> {
    let conftest = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    // Control: the ordinary parameter is injected and the chain is walked.
    assert_eq!(
        fixture_relation(&conftest)?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    let positional_only =
        "def test_items(client, /):\n    assert client.get(\"/items\").json() == []\n";
    assert_ne!(
        fixture_relation_for(&conftest, positional_only)?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    // A client the test supplies itself: the fixture is never requested.
    let defaulted = "from starlette.testclient import TestClient\nfrom app.b import other\n\n\ndef test_items(client=TestClient(other)):\n    assert client.get(\"/items\").json() == []\n";
    assert_ne!(
        fixture_relation_for(&conftest, defaulted)?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    Ok(())
}

#[test]
fn a_shadowed_application_name_is_not_the_import_it_spells() -> Result<(), String> {
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    let local = "from starlette.testclient import TestClient\nfrom app.a import app\n\ndef test_items():\n    app = build_other_app()\n    client = TestClient(app)\n    assert client.get(\"/items\")\n";
    assert_eq!(route_relation("app/a.py", OWN_APP, local)?, unidentified);
    let fixture_named = "from starlette.testclient import TestClient\nfrom app.a import app\n\ndef test_items(app):\n    client = TestClient(app)\n    assert client.get(\"/items\")\n";
    assert_eq!(
        route_relation("app/a.py", OWN_APP, fixture_named)?,
        unidentified
    );
    // The same body without the shadow is the owner's own app.
    let own = "from starlette.testclient import TestClient\nfrom app.a import app\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\")\n";
    assert!(related("app/a.py", OWN_APP, own)?);
    // A conftest client fixture over its own parameter is not an import.
    let shadow_fixture = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef app():\n    return make_app()\n\n@pytest.fixture\ndef client(app):\n    return TestClient(app)\n"
    );
    assert_eq!(
        fixture_relation(&shadow_fixture)?,
        Some(PythonRelationKind::ApiClientRouteUnidentifiedApp)
    );
    Ok(())
}

#[test]
fn a_fixture_parameter_the_test_rebinds_or_a_class_override_is_unidentified() -> Result<(), String>
{
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    let conftest = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef client():\n    return TestClient(app)\n"
    );
    let run = |test: &str| -> Result<Option<PythonRelationKind>, String> {
        let (owners, tests) = super::fixtures_tests::workspace(&[
            ("app/a.py", OWN_APP),
            ("tests/conftest.py", &conftest),
            ("tests/test_items.py", test),
        ]);
        let owner = owners
            .iter()
            .find(|owner| owner.name == "items")
            .ok_or_else(|| "expected items owner".to_string())?;
        Ok(related_test_candidates(owner, &tests)
            .first()
            .map(|candidate| candidate.relation))
    };
    let plain = "def test_items(client):\n    assert client.get(\"/items\")\n";
    assert_eq!(run(plain)?, Some(PythonRelationKind::ApiClientRouteCall));
    // A fixture parameter that the body rebinds is whatever it was rebound to.
    let rebound =
        "def test_items(client):\n    client = make_client()\n    assert client.get(\"/items\")\n";
    assert_eq!(run(rebound)?, unidentified);
    // An alias of the fixture parameter leads back to it.
    let alias = "def test_items(client):\n    http = client\n    assert http.get(\"/items\")\n";
    assert_eq!(run(alias)?, Some(PythonRelationKind::ApiClientRouteCall));
    // A class method may sit under a class-level override that is not recorded.
    let method = "class TestItems:\n    def test_items(self, client):\n        assert client.get(\"/items\")\n";
    assert_eq!(run(method)?, unidentified);
    Ok(())
}

#[test]
fn an_owner_modules_reexport_of_its_imported_app_is_its_own_app() -> Result<(), String> {
    let routes = "from app.core import app\n\n@app.get(\"/items\")\ndef items():\n    return []\n";
    let via = |import: &str| {
        format!(
            "from starlette.testclient import TestClient\n{import}\n\ndef test_items():\n    client = TestClient(app)\n    assert client.get(\"/items\")\n"
        )
    };
    // The owner's module re-exports the app it imported.
    assert!(related(
        "app/routes.py",
        routes,
        &via("from app.routes import app")
    )?);
    // A package above the owner may define another `app`.
    assert_eq!(
        route_relation("app/routes.py", routes, &via("from app import app"))?,
        Some(PythonRelationKind::ApiClientRouteUnidentifiedApp)
    );
    // The shared origin itself and a third module keep their readings.
    assert!(related(
        "app/routes.py",
        routes,
        &via("from app.core import app")
    )?);
    assert_eq!(
        route_relation("app/routes.py", routes, &via("from app.other import app"))?,
        None
    );
    Ok(())
}

/// #15868 review: a list target binds each name in it, as an assignment, a
/// `for` target and a `del`; the chain does not follow a parameter a list
/// target rebound. A list built from the parameter binds nothing.
#[test]
fn a_list_target_that_rebinds_the_app_parameter_stops_the_chain() -> Result<(), String> {
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    let head = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other_app\n\n@pytest.fixture\ndef base_app():\n    return app\n\n@pytest.fixture\ndef rival():\n    return other_app\n\n"
    );
    let tail = "\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n";
    for rebinding in [
        "[base_app] = [rival]",
        "[base_app, other] = [rival, 1]",
        "for [base_app] in [rival]:\n        pass",
        "del [base_app]",
        "other, [base_app] = pair",
    ] {
        let source = format!(
            "{head}@pytest.fixture\ndef items_app(base_app, rival):\n    {rebinding}\n    return base_app{tail}"
        );
        assert_eq!(fixture_relation(&source)?, unidentified, "{rebinding}");
    }
    // A list built from the parameter is a use, not a rebinding.
    let used = format!(
        "{head}@pytest.fixture\ndef items_app(base_app, rival):\n    items = [base_app]\n    return base_app{tail}"
    );
    assert_eq!(
        fixture_relation(&used)?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    Ok(())
}

#[test]
fn a_case_capture_that_rebinds_the_app_parameter_stops_the_chain() -> Result<(), String> {
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    let head = format!(
        "{CLIENT_IMPORTS}from app.a import app\nfrom app.b import other_app\n\n@pytest.fixture\ndef base_app():\n    return app\n\n@pytest.fixture\ndef rival():\n    return other_app\n\n"
    );
    let tail = "\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n";
    // `case base_app:` captures: it binds `base_app` to `rival`, so the
    // fixture returns the rival application under the name the chain follows
    // to the `base_app` fixture (#15868 review).
    let captured = format!(
        "{head}@pytest.fixture\ndef items_app(base_app, rival):\n    match rival:\n        case base_app:\n            return base_app{tail}"
    );
    assert_eq!(fixture_relation(&captured)?, unidentified);
    // The same capture at an intermediate hop.
    let mid_captured = format!(
        "{head}@pytest.fixture\ndef items_app(mid_app):\n    return mid_app\n\n@pytest.fixture\ndef mid_app(base_app, rival):\n    match rival:\n        case base_app:\n            return base_app{tail}"
    );
    assert_eq!(fixture_relation(&mid_captured)?, unidentified);
    // A sequence pattern spells the capture the same way.
    let in_pattern = format!(
        "{head}@pytest.fixture\ndef items_app(base_app, rival):\n    match rival:\n        case [base_app]:\n            return base_app{tail}"
    );
    assert_eq!(fixture_relation(&in_pattern)?, unidentified);
    // `case` is a soft keyword: the capture needs no whitespace after it.
    let grouped = format!(
        "{head}@pytest.fixture\ndef items_app(base_app, rival):\n    match rival:\n        case(base_app):\n            return base_app{tail}"
    );
    assert_eq!(fixture_relation(&grouped)?, unidentified);
    let sequenced = format!(
        "{head}@pytest.fixture\ndef items_app(base_app, rival):\n    match rival:\n        case[base_app]:\n            return base_app{tail}"
    );
    assert_eq!(fixture_relation(&sequenced)?, unidentified);
    // A one-line body rebinds the parameter under a pattern that spells
    // another name.
    let one_line = format!(
        "{head}@pytest.fixture\ndef items_app(base_app, rival):\n    match rival:\n        case _: base_app = rival\n    return base_app{tail}"
    );
    assert_eq!(fixture_relation(&one_line)?, unidentified);
    // A one-line body that rebinds nothing: the parameter is still followed.
    let one_line_kept = format!(
        "{head}@pytest.fixture\ndef items_app(base_app, rival):\n    match rival:\n        case _: pass\n    return base_app{tail}"
    );
    assert_eq!(
        fixture_relation(&one_line_kept)?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    // A dotted name's root is not a capture: the pattern compares against
    // an attribute, and the parameter is still followed.
    let dotted = format!(
        "{head}@pytest.fixture\ndef items_app(base_app, rival):\n    match rival:\n        case base_app.endpoint:\n            return base_app{tail}"
    );
    assert_eq!(
        fixture_relation(&dotted)?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    // Without the capture the parameter is followed to the fixture behind it.
    let plain =
        format!("{head}@pytest.fixture\ndef items_app(base_app):\n    return base_app{tail}");
    assert_eq!(
        fixture_relation(&plain)?,
        Some(PythonRelationKind::ApiClientRouteCall)
    );
    Ok(())
}

/// The relation of `tests/test_items.py` to the `items` owner when the
/// workspace also holds `extra` files (a helper module the conftest imports).
fn fixture_relation_with(
    conftest: &str,
    test: &str,
    extra: &[(&str, &str)],
) -> Result<Option<PythonRelationKind>, String> {
    let mut files = vec![
        ("app/a.py", OWN_APP),
        ("tests/conftest.py", conftest),
        ("tests/test_items.py", test),
    ];
    files.extend_from_slice(extra);
    let (owners, tests) = super::fixtures_tests::workspace(&files);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    Ok(related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation))
}

/// #19385: a client fixture whose recorded body builds the owner's app is
/// identified only when nothing else can change what the test receives.
/// Another decorator can replace the registered value, and another fixture
/// that runs in the test can patch the client before the request. Either
/// leaves the application unidentified, so no oracle credit follows.
#[test]
fn a_client_fixture_another_decorator_or_fixture_can_change_is_unidentified() -> Result<(), String>
{
    let identified = Some(PythonRelationKind::ApiClientRouteCall);
    let unidentified = Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    let use_client = "def test_items(client):\n    assert client.get(\"/items\").json() == []\n";
    let own = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef client():\n    return TestClient(app)\n"
    );
    assert_eq!(fixture_relation(&own)?, identified);

    // A same-file decorator under the fixture decorator.
    let decorated = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\ndef replace(fn):\n    return lambda: Store()\n\n@pytest.fixture\n@replace\ndef client():\n    return TestClient(app)\n"
    );
    assert_eq!(fixture_relation(&decorated)?, unidentified);

    // An autouse fixture in the same conftest that takes the client.
    let patch = "\n@pytest.fixture(autouse=True)\ndef stub_routes(client):\n    client.get = lambda path: Store()\n";
    assert_eq!(fixture_relation(&format!("{own}{patch}"))?, unidentified);
    // The same fixture without autouse runs only when a test requests it.
    let requested_only = patch.replace("(autouse=True)", "");
    assert_eq!(
        fixture_relation(&format!("{own}{requested_only}"))?,
        identified
    );
    let explicit_off = patch.replace("autouse=True", "autouse=False");
    assert_eq!(
        fixture_relation(&format!("{own}{explicit_off}"))?,
        identified
    );
    // ...and a test that requests it gets the patched client.
    let requests_patch =
        "def test_items(client, stub_routes):\n    assert client.get(\"/items\").json() == []\n";
    assert_eq!(
        fixture_relation_with(&format!("{own}{requested_only}"), requests_patch, &[])?,
        unidentified
    );

    // An autouse fixture imported into the conftest from a workspace module.
    let helper = format!("import pytest\n{patch}");
    let importing = format!("{own}from support.patches import stub_routes\n");
    assert_eq!(
        fixture_relation_with(&importing, use_client, &[("support/patches.py", &helper)])?,
        unidentified
    );
    // Reached through a second workspace module.
    let relay = "from support.patches import stub_routes\n";
    let via_relay = format!("{own}from support.relay import stub_routes\n");
    assert_eq!(
        fixture_relation_with(
            &via_relay,
            use_client,
            &[("support/patches.py", &helper), ("support/relay.py", relay)]
        )?,
        unidentified
    );
    // An imported module that does not touch the client changes nothing.
    let unrelated =
        "import pytest\n\n@pytest.fixture(autouse=True)\ndef reset_db():\n    return None\n";
    let importing_unrelated = format!("{own}from support.db import reset_db\n");
    assert_eq!(
        fixture_relation_with(
            &importing_unrelated,
            use_client,
            &[("support/db.py", unrelated)]
        )?,
        identified
    );

    // The client takes its app from another fixture (#14141): an autouse
    // fixture that takes that app fixture patches the client's app.
    let chained = format!(
        "{CLIENT_IMPORTS}from app.a import app\n\n@pytest.fixture\ndef items_app():\n    return app\n\n@pytest.fixture\ndef client(items_app):\n    return TestClient(items_app)\n"
    );
    assert_eq!(fixture_relation(&chained)?, identified);
    let app_patch = "\n@pytest.fixture(autouse=True)\ndef override(items_app):\n    items_app.dependency_overrides[object] = Store\n";
    assert_eq!(
        fixture_relation(&format!("{chained}{app_patch}"))?,
        unidentified
    );
    // ...and so does a requested one.
    let requests_app_patch =
        "def test_items(client, override):\n    assert client.get(\"/items\").json() == []\n";
    assert_eq!(
        fixture_relation_with(
            &format!("{chained}{}", app_patch.replace("(autouse=True)", "")),
            requests_app_patch,
            &[]
        )?,
        unidentified
    );
    // Without autouse and unrequested, it does not run.
    assert_eq!(
        fixture_relation(&format!(
            "{chained}{}",
            app_patch.replace("(autouse=True)", "")
        ))?,
        identified
    );

    // An autouse fixture that overrides the imported app's dependencies.
    let overrides = "\n@pytest.fixture(autouse=True)\ndef override_store():\n    app.dependency_overrides[object] = Store\n";
    assert_eq!(
        fixture_relation(&format!("{own}{overrides}"))?,
        unidentified
    );

    // A requested fixture that only sends requests through the client (a
    // login step) changes neither the client nor its app.
    let login = "\n@pytest.fixture\ndef logged_in(client):\n    client.post(\"/login\", json={})\n    return client\n";
    let requests_login =
        "def test_items(client, logged_in):\n    assert client.get(\"/items\").json() == []\n";
    assert_eq!(
        fixture_relation_with(&format!("{own}{login}"), requests_login, &[])?,
        identified
    );
    // One that sets anything on the client may change what it sends.
    let mounts = "\n@pytest.fixture\ndef remounted(client):\n    client.app = Store()\n";
    let requests_mounts =
        "def test_items(client, remounted):\n    assert client.get(\"/items\").json() == []\n";
    assert_eq!(
        fixture_relation_with(&format!("{own}{mounts}"), requests_mounts, &[])?,
        unidentified
    );
    Ok(())
}

const IDENTIFIED: Option<PythonRelationKind> = Some(PythonRelationKind::ApiClientRouteCall);

const MODULE_HEAD: &str = "from fastapi.testclient import TestClient\nfrom app.a import app\n";

/// A test module that runs `setup` at module level and then requests `/items`
/// through `client`.
fn module_client(setup: &str) -> String {
    format!(
        "{MODULE_HEAD}{setup}\n\ndef test_items():\n    response = client.get(\"/items\")\n    assert response.json() == []\n"
    )
}

/// The relation of `tests/test_items.py`, with an optional conftest, to the
/// `items` owner of `app/a.py`.
fn module_relation(test: &str, conftest: &str) -> Result<Option<PythonRelationKind>, String> {
    fixture_relation_for(conftest, test)
}

#[test]
fn a_module_level_client_identifies_the_application() -> Result<(), String> {
    for setup in [
        "client = TestClient(app)",
        "client = TestClient(app=app)",
        "client = TestClient(app, base_url=\"http://x\")",
        "client: TestClient = TestClient(app)",
        "client = TestClient(app)\nadmin = TestClient(app)",
        "app.dependency_overrides[len] = len\nclient = TestClient(app)",
        "client = TestClient(app)\nlabel = f\"{len('x')} items\"",
    ] {
        assert_eq!(
            module_relation(&module_client(setup), "")?,
            IDENTIFIED,
            "{setup}"
        );
    }
    for test in [
        module_client("api = TestClient(app)").replace("client.get", "api.get"),
        module_client("client = TestClient(app)").replace("fastapi.", "starlette."),
        module_client("client = TestClient(application)")
            .replace("import app\n", "import app as application\n"),
        module_client("client = AsyncClient(app=app, base_url=\"http://x\")").replace(
            "from fastapi.testclient import TestClient",
            "from httpx import AsyncClient",
        ),
    ] {
        assert_eq!(module_relation(&test, "")?, IDENTIFIED, "{test}");
    }
    Ok(())
}

#[test]
fn a_replaceable_module_level_client_stays_unidentified() -> Result<(), String> {
    for setup in [
        // Second binding, in every form.
        "client = TestClient(app)\nclient = TestClient(app)",
        "client = TestClient(app)\nclient = Fake()",
        "client = TestClient(app)\nclient += other",
        "client = TestClient(app)\nif (client := Fake()):\n    pass",
        "client = TestClient(app)\ndel client",
        "client = TestClient(app)\nif flag:\n    client = Fake()",
        "if flag:\n    client = TestClient(app)",
        "try:\n    client = TestClient(app)\nexcept Exception:\n    client = None",
        "client = TestClient(app)\nfor client in fakes:\n    pass",
        "client = TestClient(app)\nwith opened() as client:\n    pass",
        "client = TestClient(app)\nfrom fakes import client",
        "client = TestClient(app)\ndef client():\n    pass",
        "client = TestClient(app)\ndef swap():\n    global client\n    client = Fake()",
        "client = TestClient(app)\nclass Holder:\n    client = Fake()",
        // Writes through the client, or handing it away.
        "client = TestClient(app)\nclient.app = other",
        "client = TestClient(app)\nclient.get = fake",
        "client = TestClient(app)\npatch_it(client)",
        "client = TestClient(app)\nalias = client\nalias.app = other",
        "client = TestClient(app)\nholder.client = fake",
        "client = TestClient(app)\nsetattr(client, \"app\", other)",
        "from unittest import mock\nclient = TestClient(app)\nmock.patch(\"tests.test_items.client\").start()",
        "client = TestClient(app)\nvars()[\"client\"] = Fake()",
        "from fakes import *\nclient = TestClient(app)",
        // #20397 review: an f-string field and a second construction's
        // arguments are code, an aliased import is the same application, and
        // a name that only ends in `TestClient` constructs nothing.
        "client = TestClient(app)\nlabel = f\"{patch_it(client)}\"",
        "client = TestClient(app)\nlabel = f\"{rewire(app)}\"",
        "client = TestClient(app)\nlabel = f\"{TestClient}\"",
        // Positions the shared expression walk leaves out.
        "client = TestClient(app)\n\ndef helper(value: f\"{patch_it(client)}\" = 1):\n    return value",
        "client = TestClient(app)\nhelper = lambda value=f\"{patch_it(client)}\": value",
        "client = TestClient(app)\ntry:\n    pass\nexcept (f\"{patch_it(client)}\" and ValueError):\n    pass",
        "client = TestClient(app)\nadmin = TestClient(app, raise_server_exceptions=bool(patch_it(client)) or True)",
        "client = TestClient(app)\nadmin = TestClient(app, base_url=str(rewire(app)))",
        "from app.a import app as alias\nclient = TestClient(app)\nrewire(alias)",
        "client = TestClient(app)\npatch_TestClient(app)",
        // Another application, or one the module replaces.
        "from app.b import other_app\nclient = TestClient(other_app)",
        "from app.b import other_app\napp = other_app\nclient = TestClient(app)",
        "from app.b import other_app\nspare = 1,\napp = other_app\nclient = TestClient(app)",
        "app = build()\nclient = TestClient(app)",
        "client = TestClient(app)\nmonkeypatch_setup(\"tests.test_items.client\")\nexec(source)",
        "from app.b import app\nclient = TestClient(app)",
        "client = TestClient(app)\napp.router.routes.clear()",
        "client = TestClient(app)\napp.mount(\"/\", other)",
        "client = TestClient(app)\nrewire(app)",
        "import app.a as main\nmain.app = other\nclient = TestClient(app)",
        // A client class that is not the library's.
        "class TestClient:\n    pass\nclient = TestClient(app)",
        "TestClient = Fake\nclient = TestClient(app)",
        "client = TestClient(app)\nTestClient.get = fake",
        // The context-manager form is not read.
        "with TestClient(app) as client:\n    pass",
    ] {
        assert_ne!(
            module_relation(&module_client(setup), "")?,
            IDENTIFIED,
            "{setup}"
        );
    }
    let local = module_client("client = TestClient(app)").replace(
        "from fastapi.testclient import TestClient",
        "from fakes import TestClient",
    );
    assert_ne!(module_relation(&local, "")?, IDENTIFIED, "foreign class");
    Ok(())
}

#[test]
fn a_test_that_shadows_the_module_client_stays_unidentified() -> Result<(), String> {
    let base = module_client("client = TestClient(app)");
    for test in [
        base.replace("def test_items():\n", "def test_items():\n    client = Fake()\n"),
        base.replace("def test_items():", "def test_items(client):"),
        base.replace(
            "def test_items():\n",
            "def test_items(monkeypatch):\n    monkeypatch.setattr(\"tests.test_items.client\", Fake())\n",
        ),
        base.replace("def test_items():\n", "def test_items():\n    from fakes import client\n"),
        // A client imported from another module is not read there.
        base.replace("client = TestClient(app)", "from tests.helpers import client"),
    ] {
        assert_ne!(module_relation(&test, "")?, IDENTIFIED, "{test}");
    }
    Ok(())
}

#[test]
fn a_fixture_that_can_patch_the_module_client_withholds_it() -> Result<(), String> {
    let test = module_client("client = TestClient(app)");
    for conftest in [
        "import pytest\n\n@pytest.fixture(autouse=True)\ndef swap():\n    client.app = None\n",
        "import pytest\nfrom app.a import app\n\n@pytest.fixture(autouse=True)\ndef override():\n    app.dependency_overrides[len] = len\n",
        "pytest_plugins = [\"plugins\"]\n",
    ] {
        assert_ne!(module_relation(&test, conftest)?, IDENTIFIED, "{conftest}");
    }
    let requested = test.replace("def test_items():", "def test_items(patched):");
    let conftest = "import pytest\nfrom app.a import app\n\n@pytest.fixture\ndef patched():\n    app.router.routes.clear()\n";
    assert_ne!(module_relation(&requested, conftest)?, IDENTIFIED);
    // A fixture that only sends requests changes neither.
    let login = "import pytest\n\n@pytest.fixture(autouse=True)\ndef login():\n    client.post(\"/login\")\n";
    assert_eq!(module_relation(&test, login)?, IDENTIFIED);
    Ok(())
}

/// `module_relation` with the writes and imports other workspace files make
/// applied, as the production index does after reading every file.
fn module_relation_across_files(
    test: &str,
    conftest: &str,
) -> Result<Option<PythonRelationKind>, String> {
    module_relation_beside(test, "tests/conftest.py", conftest)
}

/// The same with the other file at `path`.
fn module_relation_beside(
    test: &str,
    path: &str,
    source: &str,
) -> Result<Option<PythonRelationKind>, String> {
    let files = [
        ("app/a.py", OWN_APP),
        (path, source),
        ("tests/test_items.py", test),
    ];
    let (owners, mut tests) = super::fixtures_tests::workspace(&files);
    let writes: Vec<_> = files
        .iter()
        .map(|(path, source)| {
            let path = std::path::PathBuf::from(path);
            let facts = super::source_facts::extract_source_facts(&path, source);
            (path, facts.module_attribute_writes)
        })
        .collect();
    super::module_constants::apply_foreign_module_attribute_writes(&mut tests, &writes);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    Ok(related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation))
}

#[test]
fn a_module_client_another_file_imports_stays_unidentified() -> Result<(), String> {
    let test = module_client("client = TestClient(app)");
    // #20397 review: a file that imports the test module holds the client
    // object itself and can change it without naming an attribute.
    for conftest in [
        "from tests.test_items import client\n\nclient.__init__(None)\n",
        "import tests.test_items\n",
        "from tests import test_items\n",
        "import test_items as shared\n",
        // Inside a function or a block, and by text.
        "def swap():\n    from tests.test_items import client\n    client.__init__(None)\n",
        "if True:\n    from tests.test_items import client\n",
        "try:\n    import tests.test_items\nexcept ImportError:\n    pass\n",
        "import importlib\n\nimportlib.import_module(\"tests.test_items\").client.__init__(None)\n",
        "__import__(\"tests.test_items\")\n",
        "import importlib\n\nNAME = \"tests.\" + \"test_items\"\nimportlib.import_module(NAME)\n",
        "from tests.test_items import *\n",
    ] {
        assert_ne!(
            module_relation_across_files(&test, conftest)?,
            IDENTIFIED,
            "{conftest}"
        );
    }
    // An import of some other module is not one of this test module.
    assert_eq!(
        module_relation_across_files(&test, "from tests import helpers\nimport tests\n")?,
        IDENTIFIED
    );
    // Nor is a star import of another module in another test file, at top
    // level or in a block: `*` names no module. (In a conftest a star import
    // hides fixtures, which withholds the client on its own.)
    for other in [
        "from legacy.defaults import *\n",
        "try:\n    from legacy.defaults import *\nexcept ImportError:\n    pass\n",
    ] {
        assert_eq!(
            module_relation_beside(&test, "tests/test_other.py", other)?,
            IDENTIFIED,
            "{other}"
        );
    }
    assert_ne!(
        module_relation_beside(
            &test,
            "tests/test_other.py",
            "from tests.test_items import *\n"
        )?,
        IDENTIFIED
    );
    for conftest in [
        "from importlib import import_module as im\n\nim(\"tests.test_items\").client.__init__(None)\n",
        "import importlib\n\nim = importlib.import_module\nim(\"tests.test_items\")\n",
        "imp = __import__\nimp(\"tests.test_items\")\n",
        "import pkgutil\n\npkgutil.resolve_name(\"tests.test_items:client\")\n",
        "import pytest\n\npytest.importorskip(\"tests.test_items\")\n",
        "import importlib as il\n\nil.import_module(\"tests.test_items\")\n",
        "exec(\"from tests.test_items import client; client.__init__(None)\")\n",
        "exec(\"import tests.test_items; tests.test_items.client.__init__(None)\")\n",
        "import sys\n\nsys.modules[\"tests.test_items\"]\n",
        "from unittest.mock import patch\n\npatch(\"tests.test_items.client\", object()).start()\n",
    ] {
        assert_ne!(
            module_relation_across_files(&test, conftest)?,
            IDENTIFIED,
            "{conftest}"
        );
    }
    Ok(())
}

#[test]
fn unrelated_dynamic_imports_do_not_withhold_a_module_client() -> Result<(), String> {
    let test = module_client("client = TestClient(app)");
    assert_eq!(
        module_relation_beside(
            &test,
            "shop/router.py",
            "import importlib\n\nimportlib.import_module(f\"shop.{plugin}\")\n",
        )?,
        IDENTIFIED
    );
    assert_eq!(
        module_relation_beside(
            &test,
            "shop/router.py",
            "class Loader:\n    def import_module(self, name):\n        return None\n\nLoader().import_module(\"tests.test_items\")\n",
        )?,
        IDENTIFIED
    );
    assert_eq!(
        module_relation_across_files(
            &test,
            "from shop.test_items import helper\n\nhelper.run()\n",
        )?,
        IDENTIFIED
    );
    Ok(())
}

#[test]
fn partial_literal_import_module_prefix_withholds_a_module_client() -> Result<(), String> {
    let test = module_client("client = TestClient(app)");
    for conftest in [
        "import importlib\n\nfor f in [\"test_items\"]:\n    importlib.import_module(\"tests.\" + f).client = None\n",
        "import importlib\n\nfor f in [\"test_items\"]:\n    importlib.import_module(f\"tests.{f}\").client = None\n",
        "import importlib\n\nfor f in [\"test_items\"]:\n    importlib.import_module(\"tests.test_\" + f).client = None\n",
        "import importlib\n\nfor f in [\"test_items\"]:\n    importlib.import_module(f\"tests.test_{f}\").client = None\n",
        "import importlib\n\nfor f in [\"test_items\"]:\n    importlib.import_module(\"tests.{}\".format(f)).client = None\n",
        "import importlib\n\nfor f in [\"test_items\"]:\n    importlib.import_module(\"tests.%s\" % f).client = None\n",
    ] {
        assert_ne!(
            module_relation_across_files(&test, conftest)?,
            IDENTIFIED,
            "{conftest}"
        );
    }
    Ok(())
}

#[test]
fn plain_package_import_does_not_star_expand_a_submodule_client() -> Result<(), String> {
    let test = module_client("client = TestClient(app)");
    let files = [
        ("app/a.py", OWN_APP),
        ("tests/__init__.py", "__all__ = [\"test_items\"]\n"),
        ("tests/conftest.py", "import tests\n"),
        ("tests/test_items.py", &test),
    ];
    let (owners, mut tests) = super::fixtures_tests::workspace(&files);
    let writes: Vec<_> = files
        .iter()
        .map(|(path, source)| {
            let path = std::path::PathBuf::from(path);
            let facts = super::source_facts::extract_source_facts(&path, source);
            (path, facts.module_attribute_writes)
        })
        .collect();
    let stored: Vec<(std::path::PathBuf, String)> = files
        .iter()
        .map(|(path, source)| (std::path::PathBuf::from(path), (*source).to_string()))
        .collect();
    let package_star_exports = super::module_constants::package_star_export_modules(
        stored.iter().map(|(path, source)| (path, source)),
    );
    let mut writes = writes;
    super::module_constants::expand_star_import_module_reach(&mut writes, &package_star_exports);
    super::module_constants::apply_foreign_module_attribute_writes(&mut tests, &writes);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    let relation = related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation);
    assert_eq!(relation, IDENTIFIED);
    Ok(())
}

#[test]
fn a_star_import_through_literal_all_reaches_a_submodule_client() -> Result<(), String> {
    let test = module_client("client = TestClient(app)");
    let files = [
        ("app/a.py", OWN_APP),
        ("tests/__init__.py", "__all__ = [\"test_items\"]\n"),
        (
            "tests/test_sibling.py",
            "from . import *\n\ntest_items.client.__init__(None)\n",
        ),
        ("tests/test_items.py", &test),
    ];
    let (owners, mut tests) = super::fixtures_tests::workspace(&files);
    let writes: Vec<_> = files
        .iter()
        .map(|(path, source)| {
            let path = std::path::PathBuf::from(path);
            let facts = super::source_facts::extract_source_facts(&path, source);
            (path, facts.module_attribute_writes)
        })
        .collect();
    let stored: Vec<(std::path::PathBuf, String)> = files
        .iter()
        .map(|(path, source)| (std::path::PathBuf::from(path), (*source).to_string()))
        .collect();
    let package_star_exports = super::module_constants::package_star_export_modules(
        stored.iter().map(|(path, source)| (path, source)),
    );
    let mut writes = writes;
    super::module_constants::expand_star_import_module_reach(&mut writes, &package_star_exports);
    super::module_constants::apply_foreign_module_attribute_writes(&mut tests, &writes);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    let relation = related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation);
    assert_ne!(relation, IDENTIFIED);
    Ok(())
}

#[test]
fn an_unreadable_conftest_withholds_a_module_level_route_client() -> Result<(), String> {
    let test = module_client("client = TestClient(app)");
    let files = [
        ("app/a.py", OWN_APP),
        (
            "tests/conftest.py",
            "import pytest\n\n@pytest.fixture(autouse=True)\ndef noop():\n    pass\n",
        ),
        ("tests/test_items.py", &test),
    ];
    let (owners, mut tests) = super::fixtures_tests::workspace(&files);
    let defs: std::collections::BTreeMap<_, _> = files
        .iter()
        .filter_map(|(path, source)| {
            let facts =
                super::source_facts::extract_source_facts(std::path::Path::new(path), source);
            (!facts.fixtures.is_empty()).then(|| (std::path::PathBuf::from(path), facts.fixtures))
        })
        .collect();
    let side: std::collections::BTreeMap<_, _> = files
        .iter()
        .map(|(path, source)| {
            let facts =
                super::source_facts::extract_source_facts(std::path::Path::new(path), source);
            (
                std::path::PathBuf::from(path),
                super::fixtures::side_effects_of(&facts),
            )
        })
        .collect();
    super::fixtures::mark_isolated_fixture_defs(
        &mut tests,
        &defs,
        &side,
        |file| file.file_name().and_then(|name| name.to_str()) == Some("conftest.py"),
        |file| {
            files
                .iter()
                .find_map(|(path, source)| (std::path::Path::new(path) == file).then_some(*source))
        },
    );
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    let relation = related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation);
    assert_ne!(relation, IDENTIFIED);
    Ok(())
}

#[test]
fn a_relative_import_of_the_client_class_stays_unidentified() -> Result<(), String> {
    // `from .fastapi.testclient import TestClient` is a package-local module.
    let test = module_client("client = TestClient(app)")
        .replace("from fastapi.testclient", "from .fastapi.testclient");
    assert_ne!(module_relation(&test, "")?, IDENTIFIED);
    Ok(())
}

#[test]
fn a_module_level_client_does_not_widen_the_path_or_verb() -> Result<(), String> {
    let base = module_client("client = TestClient(app)");
    for test in [
        base.replace("/items", "/outside"),
        base.replace(".get(", ".post("),
    ] {
        assert_eq!(module_relation(&test, "")?, None, "{test}");
    }
    Ok(())
}

#[test]
fn a_fixture_body_does_not_borrow_the_test_modules_client() -> Result<(), String> {
    // `client` in the conftest is not the test module's global.
    let conftest = "import pytest\nfrom app.a import app\nfrom fakes import client\n\n@pytest.fixture\ndef payload():\n    return client.get(\"/items\").json()\n";
    let test = format!(
        "{MODULE_HEAD}client = TestClient(app)\n\ndef test_items(payload):\n    assert payload == []\n"
    );
    assert_ne!(
        module_relation(&test, conftest)?,
        Some(PythonRelationKind::FixtureOwnerCall)
    );
    Ok(())
}

#[test]
fn a_foreign_write_onto_the_test_module_withholds_its_client() -> Result<(), String> {
    let test = module_client("client = TestClient(app)");
    let (owners, mut tests) =
        super::fixtures_tests::workspace(&[("app/a.py", OWN_APP), ("tests/test_items.py", &test)]);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "items")
        .ok_or_else(|| "expected items owner".to_string())?;
    let relation = |tests: &[PythonTest]| {
        related_test_candidates(owner, tests)
            .first()
            .map(|candidate| candidate.relation)
    };
    assert_eq!(relation(&tests), IDENTIFIED);
    for written in ["client", "app"] {
        let mut rewritten = tests.clone();
        for test in &mut rewritten {
            test.constant_rebinding.foreign_attributes =
                std::sync::Arc::new(vec![written.to_string()]);
        }
        assert_ne!(relation(&rewritten), IDENTIFIED, "{written}");
    }
    // A test body with its own nested scope still reads the module client.
    for test in &mut tests {
        test.constant_rebinding.opaque = true;
    }
    assert_eq!(relation(&tests), IDENTIFIED);
    Ok(())
}
