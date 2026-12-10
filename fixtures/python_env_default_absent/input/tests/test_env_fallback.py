from idioms.env_fallback import cache_dir


def test_cache_dir(monkeypatch):
    monkeypatch.delenv("CACHE_DIR", raising=False)
    assert cache_dir() == "/tmp/cache"
