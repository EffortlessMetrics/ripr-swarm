# Fixture: python_env_default_absent

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The test removes `CACHE_DIR` with `monkeypatch.delenv(..., raising=False)`.
It calls `cache_dir()` and checks that its return equals `"/tmp/cache"`.

## When

The default for `os.environ.get("CACHE_DIR", ...)` changes from `"/tmp/cache"` to `"/var/cache"`.

## Then

With the key absent, the original function returns `"/tmp/cache"` and the edit returns `"/var/cache"`. The exact assertion fails on the edit.

```expected-classes
probe:idioms_env_fallback.py:python_preview:a0d2a570 -> exposed
```

## Must Not

Treat the deliberately removed key as an unknown ambient input.
