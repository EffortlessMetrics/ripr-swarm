from idioms.env_fallback import cache_dir


def test_cache_dir(monkeypatch):
    monkeypatch.setenv("CACHE_DIR", "/tmp/cache")
    assert cache_dir() == "/tmp/cache"
