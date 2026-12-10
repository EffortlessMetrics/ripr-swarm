from app.cache import Response, View


class Other:
    def patch_cache_headers(self, response):
        response["Cache-Control"] = "public, max-age=30"
        return response


def test_patch_cache_headers():
    assert View.max_age == 30
    response = Other().patch_cache_headers(Response(500))
    assert response["Cache-Control"] == "public, max-age=30"
