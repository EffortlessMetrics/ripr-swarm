# Fixture: python_env_default_supplied

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The test sets `CACHE_DIR` to `"/tmp/cache"` with `monkeypatch.setenv`.
It calls `cache_dir()` and checks that its return equals `"/tmp/cache"`.

## When

The default for `os.environ.get("CACHE_DIR", ...)` changes from `"/tmp/cache"` to `"/var/cache"`.

## Then

Both versions return the supplied `"/tmp/cache"`. The assertion passes on both versions and the finding identifies the untested fallback.

```expected-classes
probe:idioms_env_fallback.py:python_preview:a0d2a570 -> weakly_exposed
```

## Must Not

Credit a return assertion that passes under the same supplied value on both versions.
