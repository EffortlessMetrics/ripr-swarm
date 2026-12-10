# Fixture: python_flask_blueprint_prefix_route_reach

Spec: RIPR-SPEC-0238

Additional contract: #17647 (Flask tutorial `auth.register` shape).

## Given

`app/auth.py` binds `bp = Blueprint("auth", __name__, url_prefix="/auth")`
and registers `register` with `@bp.route("/register", methods=("POST",))`.
`create_app()` registers the blueprint. The test builds its client from
`create_app()` in a fixture and posts to `/auth/register`. The diff changes
the error message `register` returns; the real test fails on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The route's path is read as `/auth/register`, so the test relates through
`api_client_route_unidentified_app` and the finding is `static_unknown`: the
client's application is a factory the reader does not identify, so the
relation is reach only and earns no oracle credit.

```expected-classes
probe:app_auth.py:python_preview:v1-ea80a802 -> static_unknown
```

## Must Not

- Read `no_static_path` or ask for a test that calls `register(` when a
  test requests the prefixed route.
- Credit `exposed` through a client whose application is not identified.
- Infer a runtime mutation result from static evidence.
