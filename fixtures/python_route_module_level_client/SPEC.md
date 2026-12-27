# Fixture: python_route_module_level_client

Spec: RIPR-SPEC-0028

## Given

A FastAPI route `GET /ping` in `shop/app.py`, and a test module that builds
its client once at module level (`client = TestClient(app)`). The one test
asserts a key of the response body that the diff changes (#20397).

The fixture workspace enables the Python preview adapter explicitly:

```toml
[languages]
enabled = ["rust", "python"]
```

## When

```bash
cargo xtask fixtures python_route_module_level_client
```

or:

```bash
ripr check \
  --root fixtures/python_route_module_level_client/input \
  --diff fixtures/python_route_module_level_client/diff.patch \
  --mode fast
```

## Then

The Python preview adapter:

- identifies the module-level client as a client over the route's application,
- reports the changed return `exposed` through the response assertion.

## Must Not

- Execute imports, route registration, pytest, or the route handler.
- Identify a module-level client that another binding, a write or a fixture
  can replace.
- Promote Python out of preview/advisory status.
