from app.cache import Response, View


def test_cacheable_response():
    assert View().patch_cache_headers(Response(200))["Cache-Control"] == "public, max-age=30"
