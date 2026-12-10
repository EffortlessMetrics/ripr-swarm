import pytest

from app.cache import Response, View


@pytest.mark.parametrize(
    ("status", "expected"),
    [(200, "public, max-age=30"), (500, "public, max-age=30"), (404, "no-store")],
)
def test_patch_cache_headers(status, expected):
    response = View().patch_cache_headers(Response(status))
    assert response["Cache-Control"] == expected
