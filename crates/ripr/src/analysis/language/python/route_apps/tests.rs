#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Route-application aliases (#14144 factories, #14145 router inclusion):
//! the per-module facts, the workspace pass that ties them to route owners,
//! and the client relation that reads them. Every relation here runs the
//! production extraction, alias pass and relation reader over a small
//! workspace; only the workspace walk itself is skipped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::super::source_facts::extract_source_facts;
use super::super::{PythonRelationKind, fixtures, related_tests};
use super::{RouteAppAliasKind, apply_route_app_aliases};

const IDENTIFIED: Option<PythonRelationKind> = Some(PythonRelationKind::ApiClientRouteCall);
const UNIDENTIFIED: Option<PythonRelationKind> =
    Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);

const REPORTS: &str = "from fastapi import FastAPI\n\napp = FastAPI()\n\n\n@app.get(\"/reports\")\ndef reports():\n    return {\"rows\": 4}\n\n\ndef build_app():\n    return app\n";

const ROUTES: &str = "from fastapi import APIRouter\n\nrouter = APIRouter()\n\n\n@router.get(\"/items\")\ndef items():\n    return {\"count\": 2}\n";

const MAIN: &str = "from fastapi import FastAPI\n\nfrom app.routes import router\n\napp = FastAPI()\napp.include_router(router)\n";

fn test_source(imports: &str, client: &str, path: &str) -> String {
    format!(
        "from fastapi.testclient import TestClient\n{imports}\n\n\ndef test_route():\n    client = {client}\n    assert client.get(\"{path}\").json() == {{\"count\": 2}}\n"
    )
}

/// The relation of the test in `tests/test_route.py` (plus any `tests/conftest.py`
/// among `files`) to the owner named `owner`, after the alias pass over every
/// non-test file in `files`.
fn relation(
    files: &[(&str, &str)],
    owner: &str,
    test: &str,
) -> Result<Option<PythonRelationKind>, String> {
    let mut owners = Vec::new();
    let mut facts_by_file = BTreeMap::new();
    let mut fixture_defs: BTreeMap<PathBuf, Vec<_>> = BTreeMap::new();
    let mut side_by_file = BTreeMap::new();
    for (path, source) in files {
        let facts = extract_source_facts(Path::new(path), source);
        side_by_file.insert(PathBuf::from(path), fixtures::side_effects_of(&facts));
        if path.starts_with("tests/") {
            fixture_defs.insert(PathBuf::from(path), facts.fixtures);
            continue;
        }
        owners.extend(facts.owners);
        facts_by_file.insert(PathBuf::from(path), facts.route_apps);
    }
    apply_route_app_aliases(&mut owners, &facts_by_file);
    let test_facts = extract_source_facts(Path::new("tests/test_route.py"), test);
    side_by_file.insert(
        PathBuf::from("tests/test_route.py"),
        fixtures::side_effects_of(&test_facts),
    );
    let mut tests = test_facts.tests;
    fixtures::attach_fixture_defs(&mut tests, &fixture_defs);
    // Every conftest the workspace holds is in `files`; none is unreadable.
    fixtures::mark_isolated_fixture_defs(
        &mut tests,
        &fixture_defs,
        &side_by_file,
        |_| false,
        |_| None,
    );
    let owner = owners
        .iter()
        .find(|candidate| candidate.name == owner)
        .ok_or_else(|| format!("expected owner {owner}"))?;
    Ok(related_tests::related_test_candidates(owner, &tests)
        .first()
        .map(|candidate| candidate.relation))
}

#[test]
fn a_client_over_the_routes_own_factory_is_identified() -> Result<(), String> {
    let files = [("app/reports.py", REPORTS)];
    for client in ["TestClient(build_app())", "TestClient(app=build_app())"] {
        let test = test_source("from app.reports import build_app", client, "/reports");
        assert_eq!(relation(&files, "reports", &test)?, IDENTIFIED, "{client}");
    }
    // An aliased import of the factory names the same function.
    let test = test_source(
        "from app.reports import build_app as make",
        "TestClient(make())",
        "/reports",
    );
    assert_eq!(relation(&files, "reports", &test)?, IDENTIFIED);
    Ok(())
}

#[test]
fn a_client_fixture_over_the_factory_is_identified() -> Result<(), String> {
    let conftest = "import pytest\nfrom fastapi.testclient import TestClient\n\nfrom app.reports import build_app\n\n\n@pytest.fixture\ndef client():\n    return TestClient(build_app())\n";
    let files = [("app/reports.py", REPORTS), ("tests/conftest.py", conftest)];
    let test =
        "def test_route(client):\n    assert client.get(\"/reports\").json() == {\"rows\": 4}\n";
    assert_eq!(relation(&files, "reports", test)?, IDENTIFIED);
    // A fixture that takes the factory as a parameter gets whatever pytest
    // supplies under that name.
    let parameter = "import pytest\nfrom fastapi.testclient import TestClient\n\nfrom app.reports import build_app\n\n\n@pytest.fixture\ndef client(build_app):\n    return TestClient(build_app())\n";
    let files = [
        ("app/reports.py", REPORTS),
        ("tests/conftest.py", parameter),
    ];
    assert_eq!(relation(&files, "reports", test)?, UNIDENTIFIED);
    Ok(())
}

#[test]
fn a_factory_client_another_fixture_can_rebind_is_unidentified() -> Result<(), String> {
    // #19407: rebinding the factory changes the application the client
    // builds, as rebinding an application name does (#19385).
    let conftest = "import pytest\nfrom fastapi.testclient import TestClient\n\nfrom app import reports\nfrom app.reports import build_app\n\n\n@pytest.fixture\ndef client():\n    return TestClient(build_app())\n";
    let test =
        "def test_route(client):\n    assert client.get(\"/reports\").json() == {\"rows\": 4}\n";
    let files = [("app/reports.py", REPORTS), ("tests/conftest.py", conftest)];
    assert_eq!(relation(&files, "reports", test)?, IDENTIFIED);
    // An autouse fixture that patches the factory.
    let autouse = format!(
        "{conftest}\n\n@pytest.fixture(autouse=True)\ndef fake_factory(monkeypatch):\n    monkeypatch.setattr(reports, \"build_app\", lambda: None)\n"
    );
    let files = [("app/reports.py", REPORTS), ("tests/conftest.py", &autouse)];
    assert_eq!(relation(&files, "reports", test)?, UNIDENTIFIED);
    // The same fixture runs only when requested without autouse...
    let requested_only = autouse.replace("(autouse=True)", "");
    let files = [
        ("app/reports.py", REPORTS),
        ("tests/conftest.py", &requested_only),
    ];
    assert_eq!(relation(&files, "reports", test)?, IDENTIFIED);
    // ...and a test that requests it gets the patched factory.
    let requests = "def test_route(client, fake_factory):\n    assert client.get(\"/reports\").json() == {\"rows\": 4}\n";
    assert_eq!(relation(&files, "reports", requests)?, UNIDENTIFIED);
    Ok(())
}

#[test]
fn a_factory_the_reader_cannot_settle_leaves_the_client_unidentified() -> Result<(), String> {
    let app = "from fastapi import FastAPI\n\napp = FastAPI()\nother = FastAPI()\n\n\n@app.get(\"/reports\")\ndef reports():\n    return {\"rows\": 4}\n\n\n";
    for factory in [
        // Two different returns.
        "def build_app():\n    if FLAG:\n        return app\n    return other\n",
        // The application is a parameter.
        "def build_app(app=app):\n    return app\n",
        // Decorated, async, or a generator.
        "@cache\ndef build_app():\n    return app\n",
        "async def build_app():\n    return app\n",
        "def build_app():\n    yield app\n",
        // The returned name is rebound in the factory.
        "def build_app():\n    app = FastAPI()\n    return app\n",
        // The factory's name is bound twice in its module.
        "def build_app():\n    return app\n\n\nbuild_app = None\n",
        // The returned application is bound twice in its module.
        "def build_app():\n    return app\n\n\napp = other\n",
    ] {
        let source = format!("{app}{factory}");
        let test = test_source(
            "from app.reports import build_app",
            "TestClient(build_app())",
            "/reports",
        );
        assert_eq!(
            relation(&[("app/reports.py", &source)], "reports", &test)?,
            UNIDENTIFIED,
            "{factory}"
        );
    }
    // A method of a class is not a module-level factory.
    let method = format!("{app}class Factory:\n    def build_app():\n        return app\n");
    let test = test_source(
        "from app.reports import Factory",
        "TestClient(Factory.build_app())",
        "/reports",
    );
    assert_eq!(
        relation(&[("app/reports.py", &method)], "reports", &test)?,
        UNIDENTIFIED
    );
    Ok(())
}

#[test]
fn a_rebound_or_foreign_factory_is_not_identified() -> Result<(), String> {
    // The test rebinds the imported factory name.
    let rebound = "from fastapi.testclient import TestClient\nfrom app.reports import build_app\n\n\ndef test_route():\n    build_app = make_other\n    client = TestClient(build_app())\n    assert client.get(\"/reports\").json() == {\"rows\": 4}\n";
    assert_eq!(
        relation(&[("app/reports.py", REPORTS)], "reports", rebound)?,
        UNIDENTIFIED
    );
    // A factory in another module returns a rival `app` on the same path.
    let rival = "from fastapi import FastAPI\n\napp = FastAPI()\n\n\n@app.get(\"/reports\")\ndef rival_reports():\n    return {\"rows\": 9}\n\n\ndef build_app():\n    return app\n";
    let files = [("app/reports.py", REPORTS), ("app/rival.py", rival)];
    let test = test_source(
        "from app.rival import build_app",
        "TestClient(build_app())",
        "/reports",
    );
    assert_eq!(relation(&files, "reports", &test)?, UNIDENTIFIED);
    assert_eq!(relation(&files, "rival_reports", &test)?, IDENTIFIED);
    // A factory spelled the same in another module, imported from there.
    let test = test_source(
        "from app.other import build_app",
        "TestClient(build_app())",
        "/reports",
    );
    assert_eq!(
        relation(&[("app/reports.py", REPORTS)], "reports", &test)?,
        UNIDENTIFIED
    );
    Ok(())
}

#[test]
fn a_factory_in_another_module_returning_the_imported_app_is_identified() -> Result<(), String> {
    let factory = "from app.reports import app\n\n\ndef create_app():\n    app.state.ready = True\n    return app\n";
    let files = [("app/reports.py", REPORTS), ("app/factory.py", factory)];
    let test = test_source(
        "from app.factory import create_app",
        "TestClient(create_app())",
        "/reports",
    );
    assert_eq!(relation(&files, "reports", &test)?, IDENTIFIED);
    Ok(())
}

#[test]
fn a_client_over_the_application_that_includes_the_router_is_identified() -> Result<(), String> {
    let files = [("app/routes.py", ROUTES), ("app/main.py", MAIN)];
    let test = test_source("from app.main import app", "TestClient(app)", "/items");
    assert_eq!(relation(&files, "items", &test)?, IDENTIFIED);
    // Relative router import in the including module.
    let relative = MAIN.replace(
        "from app.routes import router",
        "from .routes import router",
    );
    let files = [
        ("app/routes.py", ROUTES),
        ("app/main.py", relative.as_str()),
    ];
    assert_eq!(relation(&files, "items", &test)?, IDENTIFIED);
    Ok(())
}

#[test]
fn an_application_that_does_not_include_the_router_earns_no_credit() -> Result<(), String> {
    let rival = "from fastapi import FastAPI\n\napp = FastAPI()\n";
    let files = [
        ("app/routes.py", ROUTES),
        ("app/main.py", MAIN),
        ("app/rival.py", rival),
    ];
    let test = test_source("from app.rival import app", "TestClient(app)", "/items");
    assert_eq!(relation(&files, "items", &test)?, UNIDENTIFIED);
    Ok(())
}

#[test]
fn a_prefixed_inclusion_matches_only_the_prefixed_path() -> Result<(), String> {
    let main = MAIN.replace(
        "include_router(router)",
        "include_router(router, prefix=\"/v1\")",
    );
    let files = [("app/routes.py", ROUTES), ("app/main.py", main.as_str())];
    let prefixed = test_source("from app.main import app", "TestClient(app)", "/v1/items");
    assert_eq!(relation(&files, "items", &prefixed)?, IDENTIFIED);
    // The unprefixed path is not where the application serves the route.
    let bare = test_source("from app.main import app", "TestClient(app)", "/items");
    assert_eq!(relation(&files, "items", &bare)?, UNIDENTIFIED);
    // Other keywords leave the path alone.
    let tagged = MAIN.replace(
        "include_router(router)",
        "include_router(router, tags=[\"items\"])",
    );
    let files = [("app/routes.py", ROUTES), ("app/main.py", tagged.as_str())];
    assert_eq!(relation(&files, "items", &bare)?, IDENTIFIED);
    Ok(())
}

#[test]
fn an_inclusion_the_reader_cannot_settle_fails_closed() -> Result<(), String> {
    let test = test_source("from app.main import app", "TestClient(app)", "/items");
    for main in [
        // Included by two applications.
        format!("{MAIN}admin = FastAPI()\nadmin.include_router(router)\n"),
        // Included inside a function or under a condition.
        "from fastapi import FastAPI\n\nfrom app.routes import router\n\napp = FastAPI()\n\n\ndef setup():\n    app.include_router(router)\n".to_string(),
        "from fastapi import FastAPI\n\nfrom app.routes import router\n\napp = FastAPI()\nif FLAG:\n    app.include_router(router)\n".to_string(),
        // A router chosen by a computed name.
        "from fastapi import FastAPI\n\nimport app.routes as routes\n\napp = FastAPI()\napp.include_router(getattr(routes, \"router\"))\n".to_string(),
        "from fastapi import FastAPI\n\nfrom app import routes\n\napp = FastAPI()\napp.include_router(routes.router)\n".to_string(),
        // A computed prefix, or keyword arguments unpacked from a mapping.
        MAIN.replace("include_router(router)", "include_router(router, prefix=PREFIX)"),
        MAIN.replace("include_router(router)", "include_router(router, **options)"),
        // The including application is bound twice.
        format!("{MAIN}app = FastAPI()\n"),
        // The method reached through a string.
        format!("{MAIN}getattr(app, \"include_router\")(router)\n"),
    ] {
        let files = [("app/routes.py", ROUTES), ("app/main.py", main.as_str())];
        assert_eq!(relation(&files, "items", &test)?, UNIDENTIFIED, "{main}");
    }
    // A router built with its own prefix is not served at its decorator path.
    let prefixed_router = ROUTES.replace("APIRouter()", "APIRouter(prefix=\"/api\")");
    let files = [
        ("app/routes.py", prefixed_router.as_str()),
        ("app/main.py", MAIN),
    ];
    assert_eq!(relation(&files, "items", &test)?, UNIDENTIFIED);
    // An unreadable inclusion elsewhere in the workspace withholds every alias.
    let elsewhere = "def mount(app, router):\n    app.include_router(router)\n";
    let files = [
        ("app/routes.py", ROUTES),
        ("app/main.py", MAIN),
        ("app/mount.py", elsewhere),
    ];
    assert_eq!(relation(&files, "items", &test)?, UNIDENTIFIED);
    Ok(())
}

#[test]
fn the_alias_pass_records_each_kind_for_its_receiver() {
    let reports = extract_source_facts(Path::new("app/reports.py"), REPORTS);
    let routes = extract_source_facts(Path::new("app/routes.py"), ROUTES);
    let main = extract_source_facts(Path::new("app/main.py"), MAIN);
    let mut owners = reports.owners;
    owners.extend(routes.owners);
    let facts = BTreeMap::from([
        (PathBuf::from("app/reports.py"), reports.route_apps),
        (PathBuf::from("app/routes.py"), routes.route_apps),
        (PathBuf::from("app/main.py"), main.route_apps),
    ]);
    apply_route_app_aliases(&mut owners, &facts);
    let aliases = |name: &str| {
        owners
            .iter()
            .find(|owner| owner.name == name)
            .map(|owner| {
                owner
                    .route_app_aliases
                    .iter()
                    .map(|alias| {
                        (
                            alias.receiver.clone(),
                            alias.kind.clone(),
                            alias.name.clone(),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    assert_eq!(
        aliases("reports"),
        vec![(
            "app".to_string(),
            RouteAppAliasKind::Factory,
            "build_app".to_string()
        )]
    );
    assert_eq!(
        aliases("items"),
        vec![(
            "router".to_string(),
            RouteAppAliasKind::IncludingApplication {
                prefix: String::new()
            },
            "app".to_string()
        )]
    );
    // A non-route owner gets none.
    assert!(aliases("build_app").is_empty());
}

#[test]
fn a_definition_of_include_router_is_not_an_inclusion() -> Result<(), String> {
    // A framework stand-in defines the method; only calls are inclusions.
    let framework = "class App:\n    def include_router(self, router, prefix=\"\"):\n        self.routes.update(router.routes)\n";
    let files = [
        ("app/routes.py", ROUTES),
        ("app/main.py", MAIN),
        ("app/framework.py", framework),
    ];
    let test = test_source("from app.main import app", "TestClient(app)", "/items");
    assert_eq!(relation(&files, "items", &test)?, IDENTIFIED);
    Ok(())
}

#[test]
fn a_router_from_an_unknown_constructor_or_factory_is_not_read_as_unprefixed() -> Result<(), String>
{
    // FastAPI 0.141.1: `build_router()` returning `APIRouter(prefix="/v1")`
    // serves `@router.get("/items")` at `/v1/items` once included, and
    // `/items` answers 404. The reader cannot see the prefix through the
    // call, so neither request is identified through the inclusion.
    let factory_built = "from fastapi import APIRouter\n\n\ndef build_router():\n    return APIRouter(prefix=\"/v1\")\n\n\nrouter = build_router()\n\n\n@router.get(\"/items\")\ndef items():\n    return {\"count\": 2}\n";
    for routes in [
        factory_built.to_string(),
        // A stand-in class, an aliased or rebound `APIRouter`, a positional
        // argument and a non-FastAPI `APIRouter` are not FastAPI's constructor.
        ROUTES.replace(
            "from fastapi import APIRouter",
            "from app.web import APIRouter",
        ),
        ROUTES.replace(
            "from fastapi import APIRouter\n\nrouter = APIRouter()",
            "from fastapi import APIRouter as Router\n\nrouter = Router()",
        ),
        ROUTES.replace(
            "router = APIRouter()",
            "APIRouter = make\nrouter = APIRouter()",
        ),
        ROUTES.replace("APIRouter()", "APIRouter(options)"),
    ] {
        let files = [("app/routes.py", routes.as_str()), ("app/main.py", MAIN)];
        for path in ["/items", "/v1/items"] {
            let test = test_source("from app.main import app", "TestClient(app)", path);
            let relation = relation(&files, "items", &test)?;
            assert_ne!(relation, IDENTIFIED, "{routes} {path}");
        }
    }
    // The same router built by FastAPI's constructor, spelled through the
    // module, is identified.
    let dotted = ROUTES
        .replace("from fastapi import APIRouter", "import fastapi")
        .replace("APIRouter()", "fastapi.APIRouter()");
    let files = [("app/routes.py", dotted.as_str()), ("app/main.py", MAIN)];
    let test = test_source("from app.main import app", "TestClient(app)", "/items");
    assert_eq!(relation(&files, "items", &test)?, IDENTIFIED);
    Ok(())
}
