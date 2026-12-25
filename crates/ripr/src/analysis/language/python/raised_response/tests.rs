#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Which edits of a raised `HTTPException` a request test pins (#20407). The
//! credited rows were run with FastAPI: the test passes on one side of the edit
//! and fails on the other.

use super::super::fixtures_tests::workspace;
use super::super::owner_for_changed_line;
use super::super::related_tests::related_test_candidates;
use super::*;

const APP: &str = r#"from fastapi import FastAPI, HTTPException

app = FastAPI()
items = {"foo": "Foo"}


@app.get("/items/{item_id}")
def read_item(item_id: str):
    if item_id not in items:
        raise HTTPException(status_code=409, detail="Item not found")
    return {"name": items[item_id]}
"#;

const TEST: &str = r#"import pytest
from fastapi.testclient import TestClient

from main import app


@pytest.fixture
def client():
    return TestClient(app)


def test_missing(client):
    response = client.get("/items/bar")
    assert response.status_code == 404
"#;

const OLD: &str = r#"        raise HTTPException(status_code=404, detail="Item not found")"#;

/// `old -> new, assertion, whether the assertion holds after the edit` for
/// each credit. The changed line is the first of `app` that holds `changed`;
/// it read `old`.
fn credits(
    app: &str,
    old: &str,
    changed: &str,
    test: &str,
    others: &[(&str, &str)],
) -> Result<Vec<(String, String, bool)>, String> {
    let mut files = vec![("main.py", app), ("test_main.py", test)];
    files.extend_from_slice(others);
    let (owners, tests) = workspace(&files);
    let line = app
        .lines()
        .position(|line| line.contains(changed))
        .ok_or_else(|| format!("{changed} is not in the application"))?
        + 1;
    let owner = owner_for_changed_line(Path::new("main.py"), line, &owners)
        .ok_or_else(|| "the changed line has an owner".to_string())?;
    let sources = files
        .iter()
        .map(|(file, source)| (PathBuf::from(file), source.to_string()))
        .collect();
    let edit = ModuleEdit {
        file: Path::new("main.py"),
        line,
        line_text: app.lines().nth(line - 1).unwrap_or_default(),
        old_line_text: Some(old),
        new_source: app,
    };
    let Some(raised) = raised_literal_edit(&edit, owner, &owners, &sources) else {
        return Ok(Vec::new());
    };
    Ok(
        raised_literal_credits(&raised, owner, &related_test_candidates(owner, &tests))
            .into_iter()
            .map(|read| {
                (
                    format!("{} -> {}", read.credit.old, read.credit.new),
                    read.credit.assertion.text.clone(),
                    read.pins_new,
                )
            })
            .collect(),
    )
}

fn plain(app: &str, test: &str) -> Result<Vec<(String, String, bool)>, String> {
    credits(app, OLD, "status_code=409", test, &[])
}

#[test]
fn a_pinned_status_of_the_only_raise_is_credited() -> Result<(), String> {
    assert_eq!(
        plain(APP, TEST)?,
        [(
            "404 -> 409".to_string(),
            "assert response.status_code == 404".to_string(),
            false
        )]
    );
    // The test already expects the new status.
    let updated = TEST.replace("== 404", "== 409");
    assert_eq!(plain(APP, &updated)?.first().map(|read| read.2), Some(true));
    // The request compared in place, and the framework's constant.
    let direct = TEST.replace(
        "    response = client.get(\"/items/bar\")\n    assert response.status_code == 404",
        "    assert client.get(\"/items/bar\").status_code == 404",
    );
    assert_eq!(plain(APP, &direct)?.len(), 1);
    let named = APP
        .replace(
            "import FastAPI, HTTPException",
            "import FastAPI, HTTPException, status",
        )
        .replace("status_code=409", "status_code=status.HTTP_409_CONFLICT");
    let old = OLD.replace("404", "status.HTTP_404_NOT_FOUND");
    assert_eq!(
        credits(&named, &old, "HTTP_409_CONFLICT", TEST, &[])?.len(),
        1
    );
    Ok(())
}

#[test]
fn a_wrapped_raise_reads_like_its_one_line_form() -> Result<(), String> {
    let wrapped = APP.replace(
        "HTTPException(status_code=409, detail=\"Item not found\")",
        "HTTPException(\n            status_code=409,\n            detail=\"Item not found\",\n        )",
    );
    assert_eq!(
        credits(
            &wrapped,
            "            status_code=404,",
            "status_code=409",
            TEST,
            &[]
        )?
        .len(),
        1
    );
    Ok(())
}

#[test]
fn a_pinned_detail_is_credited_through_the_body() -> Result<(), String> {
    let old = r#"        raise HTTPException(status_code=409, detail="No such item")"#;
    for (assertion, credited) in [
        ("response.json() == {\"detail\": \"No such item\"}", 1),
        ("response.json()[\"detail\"] == \"No such item\"", 1),
        ("response.json()[\"detail\"] == \"Item not found\"", 1),
        // Neither side of the edit, another key, and the status alone.
        ("response.json()[\"detail\"] == \"Other\"", 0),
        ("response.json()[\"name\"] == \"No such item\"", 0),
        ("response.status_code == 409", 0),
    ] {
        let test = TEST.replace("response.status_code == 404", assertion);
        assert_eq!(
            credits(APP, old, "Item not found", &test, &[])?.len(),
            credited,
            "{assertion}"
        );
    }
    // A raise without a detail answers the phrase of its status.
    let phrase = format!("{APP}\n\ndef fail():\n    raise HTTPException(status_code=410)\n");
    let test = TEST.replace(
        "response.status_code == 404",
        "response.json()[\"detail\"] == \"No such item\"",
    );
    assert!(credits(&phrase, old, "Item not found", &test, &[])?.is_empty());
    Ok(())
}

#[test]
fn another_handler_of_the_router_may_use_the_same_status() -> Result<(), String> {
    let other = |path: &str, call: &str| {
        format!(
            "{APP}{call}\n\n@app.get(\"{path}\")\ndef read_user(user_id: str):\n    raise HTTPException(status_code=404, detail=\"User not found\")\n"
        )
    };
    assert_eq!(plain(&other("/users/{user_id}", ""), TEST)?.len(), 1);
    for (path, call, why) in [
        ("/{kind}/{user_id}", "", "its path matches the request too"),
        (
            "/users/{user_id:path}",
            "",
            "a path converter spans segments",
        ),
        (
            "/users/{user_id}",
            "\n\nfallback = read_user\n",
            "something else names it",
        ),
    ] {
        assert!(plain(&other(path, call), TEST)?.is_empty(), "{why}");
    }
    Ok(())
}

#[test]
fn a_status_something_else_can_answer_is_not_credited() -> Result<(), String> {
    let with = |from: &str, to: &str| APP.replace(from, to);
    let guard = "    if item_id not in items:\n";
    for (app, why) in [
        (
            with(
                guard,
                "    if item_id == \"\":\n        raise HTTPException(status_code=404)\n    if item_id not in items:\n",
            ),
            "a second raise in the handler",
        ),
        (
            with(guard, "    check(item_id)\n    if item_id not in items:\n")
                + "\n\ndef check(item_id):\n    raise HTTPException(404, \"no\")\n",
            "a helper the handler calls",
        ),
        (
            with(
                guard,
                "    get_item_or_404(item_id)\n    if item_id not in items:\n",
            ),
            "a library helper that names the status",
        ),
        (
            APP.to_string() + "\n\ndef fail(code):\n    raise HTTPException(status_code=code)\n",
            "a computed status",
        ),
        (
            APP.to_string()
                + "\n\n@app.exception_handler(ValueError)\ndef on_error(request, exc):\n    return JSONResponse(status_code=exc.code, content={})\n",
            "a computed response status",
        ),
        (
            with("items = {", "app.mount(\"/items\", other)\nitems = {"),
            "a mounted application",
        ),
        (
            APP.to_string() + "\n\nclass Gone(HTTPException):\n    pass\n",
            "a subclass whose raise is not read",
        ),
        (
            with(
                "app = FastAPI()",
                "app = FastAPI()\nMissing = HTTPException",
            ),
            "a second name for the class",
        ),
        (
            with(
                guard,
                "    from fastapi import HTTPException as Missing\n    if item_id not in items:\n",
            ),
            "an import under another name",
        ),
        (
            APP.to_string()
                + "\n\n@app.exception_handler(ValueError)\ndef on_error(request, exc):\n    return JSONResponse({}, exc.code)\n",
            "a computed positional status",
        ),
        (
            APP.to_string()
                + "\n\n@app.middleware(\"http\")\nasync def late(request, call_next):\n    response = await call_next(request)\n    response.status_code += 1\n    return response\n",
            "a status written in place",
        ),
        (
            APP.to_string() + "\n\napp.router.routes.clear()\n",
            "an edited route table",
        ),
        (
            with(
                "@app.get(\"/items/{item_id}\")\ndef read_item(item_id: str):\n    if item_id not in items:\n        raise HTTPException(status_code=409, detail=\"Item not found\")\n    return {\"name\": items[item_id]}\n",
                "if items:\n\n    @app.get(\"/items/{item_id}\")\n    def read_item(item_id: str):\n        raise HTTPException(status_code=409, detail=\"Item not found\")\n",
            ),
            "a route registered on a condition",
        ),
        (
            with("def read_item", "@cached\ndef read_item"),
            "a second decorator",
        ),
        (
            with("item_id: str", "item_id: str, user=Depends(library.user)"),
            "a dependency from a library",
        ),
        (
            with(
                "import FastAPI, HTTPException",
                "import FastAPI\nfrom errors import HTTPException",
            ),
            "another class of that name",
        ),
    ] {
        assert!(plain(&app, TEST)?.is_empty(), "{why}");
    }
    let helper = [("lib/errors.py", "NOT_FOUND = 404\n")];
    assert!(credits(APP, OLD, "status_code=409", TEST, &helper)?.is_empty());
    // The framework answers 422 itself when a parameter does not validate.
    let test = TEST.replace("404", "422");
    let old = OLD.replace("404", "422");
    assert!(credits(APP, &old, "status_code=409", &test, &[])?.is_empty());
    // A documented response answers nothing.
    let documented = with(
        "\"/items/{item_id}\"",
        "\"/items/{item_id}\", responses={404: {\"description\": \"none\"}}",
    );
    assert_eq!(plain(&documented, TEST)?.len(), 1);
    Ok(())
}

#[test]
fn a_test_that_may_read_another_response_is_not_credited() -> Result<(), String> {
    let body =
        "    response = client.get(\"/items/bar\")\n    assert response.status_code == 404\n";
    for (replacement, why) in [
        (
            "    response = client.get(\"/items/bar\")\n    other = client.get(\"/nope\")\n    assert other.status_code == 404\n",
            "two requests",
        ),
        (
            "    response = client.get(\"/items/bar\")\n    response = make()\n    assert response.status_code == 404\n",
            "a rebound response",
        ),
        (
            "    response = client.get(\"/items/bar\")\n    response.status_code = 404\n    assert response.status_code == 404\n",
            "a status the test writes",
        ),
        (
            "    response = client.get(\"/items/bar\")\n    if response:\n        assert response.status_code == 404\n",
            "a conditional assertion",
        ),
        (
            "    response = client.get(\"/items/bar\")\n    assert response.status_code != 200\n",
            "an inequality",
        ),
        (
            "    response = client.get(\"/users/bar\")\n    assert response.status_code == 404\n",
            "another route",
        ),
    ] {
        assert!(
            plain(APP, &TEST.replace(body, replacement))?.is_empty(),
            "{why}"
        );
    }
    let overrides = format!("{TEST}\n\napp.dependency_overrides[app] = lambda: None\n");
    assert!(plain(APP, &overrides)?.is_empty(), "a replaced dependency");
    for (added, why) in [
        (
            "@app.exception_handler(ValueError)\ndef on_error(request, exc):\n    return None\n",
            "a handler the test module adds",
        ),
        (
            "@app.get(\"/items/bar\")\ndef stub():\n    return None\n",
            "a route the test module adds",
        ),
    ] {
        let test = format!("{TEST}\n\n{added}");
        assert!(plain(APP, &test)?.is_empty(), "{why}");
    }
    Ok(())
}

#[test]
fn an_answer_that_something_else_may_hide_is_not_credited() -> Result<(), String> {
    let wired = |line: &str| APP.replace("items = {", &format!("{line}\nitems = {{"));
    let imported = |import: &str, line: &str| format!("{import}\n{}", wired(line));
    let logging = "from starlette.middleware.base import BaseHTTPMiddleware\n\n\nclass Log(BaseHTTPMiddleware):\n    async def dispatch(self, request, call_next):\n        response = await call_next(request)\n        response.headers[\"x\"] = \"1\"\n        return response\n\n";
    for (app, credited, why) in [
        (
            imported(
                "from fastapi.middleware.cors import CORSMiddleware",
                "app.add_middleware(CORSMiddleware, allow_origins=[\"*\"])",
            ),
            1,
            "a framework middleware",
        ),
        (
            imported(logging, "app.add_middleware(Log)"),
            1,
            "a middleware that decorates the response",
        ),
        (
            imported(
                &logging.replace("return response", "return hide(response)"),
                "app.add_middleware(Log)",
            ),
            0,
            "a middleware that hands the response on",
        ),
        (
            imported(
                &logging.replace(
                    "    async def dispatch",
                    "    def __init__(self, app):\n        super().__init__(Hide(app))\n\n    async def dispatch",
                ),
                "app.add_middleware(Log)",
            ),
            0,
            "a middleware that wraps its application",
        ),
        (
            imported("from package import Hide", "app.add_middleware(Hide)"),
            0,
            "a middleware from a package",
        ),
        (
            imported(
                "from package import on_error",
                "app.add_exception_handler(HTTPException, on_error)",
            ),
            0,
            "an exception handler from a package",
        ),
        (
            imported("from package import install", "install(app)"),
            0,
            "an installer from a package",
        ),
        (
            imported("from package import Hide", "app = Hide(app)"),
            0,
            "a wrapped application",
        ),
        (
            wired("app.host(\"testserver\", other)"),
            0,
            "an application for one host",
        ),
        (
            APP.replace("FastAPI()", "FastAPI(exception_handlers=HANDLERS)"),
            0,
            "handlers given to the constructor",
        ),
        (
            APP.to_string() + "\n\napp = FastAPI(title=\"second\")\n",
            0,
            "a second application of that name",
        ),
        (
            APP.to_string()
                + "\n\nclass Raw:\n    def __init__(self, app):\n        self.app = app\n\n\napp.add_middleware(Raw)\n",
            0,
            "a middleware that takes the whole protocol",
        ),
        (
            imported(
                logging,
                "Log.dispatch = package.dispatch\napp.add_middleware(Log)",
            ),
            0,
            "a dispatch assigned later",
        ),
        (
            wired("FastAPI.build_middleware_stack = package.build"),
            0,
            "a changed framework class",
        ),
        (
            wired("package.install(globals()[\"app\"])"),
            0,
            "an application reached without its name",
        ),
    ] {
        assert_eq!(plain(&app, TEST)?.len(), credited, "{why}");
    }
    Ok(())
}

#[test]
fn a_middleware_that_may_change_the_request_gives_no_credit() -> Result<(), String> {
    let function = |line: &str, passed: &str| {
        format!(
            "{APP}\n\n@app.middleware(\"http\")\nasync def early(request, call_next):\n    {line}\n    return await call_next({passed})\n"
        )
    };
    let class = |line: &str, passed: &str| {
        let class = format!(
            "from starlette.middleware.base import BaseHTTPMiddleware\n\n\nclass Early(BaseHTTPMiddleware):\n    async def dispatch(self, request, call_next):\n        {line}\n        return await call_next({passed})\n\n    def note(self, request):\n        self.last = 1\n\n"
        );
        let app = APP.replace("items = {", "app.add_middleware(Early)\nitems = {");
        format!("{class}\n{app}")
    };
    for (line, passed, credited) in [
        ("print(request.method, request.url.path)", "request", 1),
        ("request.state.started = 1", "request", 1),
        ("token = request.headers.get(\"x-token\")", "request", 1),
        (
            "request.scope[\"path\"] = \"/v2\" + request.scope[\"path\"]",
            "request",
            0,
        ),
        ("request.scope[\"root_path\"] = \"/items\"", "request", 0),
        ("request.scope.update(path=\"/v2\")", "request", 0),
        ("scope = request.scope", "request", 0),
        ("request[\"path\"]", "request", 0),
        ("normalize(request)", "request", 0),
        ("other = request", "request", 0),
        ("request = Request(SCOPE)", "request", 0),
        ("setattr(request, \"_url\", None)", "request", 0),
        ("pass", "Request(SCOPE)", 0),
        ("pass", "OTHER", 0),
        ("call_next = package.next", "request", 0),
    ] {
        for app in [function(line, passed), class(line, passed)] {
            assert_eq!(plain(&app, TEST)?.len(), credited, "{line} {passed}");
        }
    }
    for line in [
        "self.app = other",
        "install(self)",
        "self.__dict__.update(app=other)",
    ] {
        assert!(plain(&class(line, "request"), TEST)?.is_empty(), "{line}");
        let helper = class("self.note(None)", "request").replace("self.last = 1", line);
        assert!(plain(&helper, TEST)?.is_empty(), "a helper method: {line}");
    }
    assert_eq!(plain(&class("self.note(None)", "request"), TEST)?.len(), 1);
    Ok(())
}

#[test]
fn a_client_that_may_miss_the_route_pins_no_404() -> Result<(), String> {
    let client = "    return TestClient(app)\n";
    let import = "from main import app\n";
    for (from, to, credited, why) in [
        (
            client,
            "    return TestClient(app, base_url=\"http://testserver\")\n",
            1,
            "a base address without a path",
        ),
        (
            client,
            "    with TestClient(app) as entered:\n        yield entered\n",
            1,
            "a client in a `with` block",
        ),
        (
            client,
            "    return TestClient(app, base_url=\"http://testserver/v2\")\n",
            0,
            "a base address with a path",
        ),
        (
            client,
            "    return TestClient(app, root_path=\"/v2\")\n",
            0,
            "a root path",
        ),
        (
            client,
            "    c = TestClient(app)\n    c.base_url = \"http://testserver/v2\"\n    return c\n",
            0,
            "a base address set later",
        ),
        (
            client,
            "    c = TestClient(app)\n    move(c)\n    return c\n",
            0,
            "a client handed to a function",
        ),
        (
            client,
            "    c = TestClient(app)\n    other = c\n    move(other)\n    return c\n",
            0,
            "another name for the client",
        ),
        (
            client,
            "    c = TestClient(app)\n    c.__setattr__(\"base_url\", \"http://t/v2\")\n    return c\n",
            0,
            "a base address set without an assignment",
        ),
        (
            import,
            "from main import app\n\napp = FastAPI()\n",
            0,
            "an empty application of that name",
        ),
        (
            "from fastapi.testclient import TestClient\n",
            "from fastapi.testclient import TestClient as TC\n\n\nclass TestClient(TC):\n    pass\n",
            0,
            "a subclass of the client",
        ),
    ] {
        assert_eq!(
            plain(APP, &TEST.replace(from, to))?.len(),
            credited,
            "{why}"
        );
    }
    // The framework never answers 409 itself, so the address does not matter.
    let moved = TEST
        .replace(
            "TestClient(app)",
            "TestClient(app, base_url=\"http://t/v2\")",
        )
        .replace("404", "409");
    let old = OLD.replace("404", "410");
    assert_eq!(credits(APP, &old, "status_code=409", &moved, &[])?.len(), 1);
    Ok(())
}
