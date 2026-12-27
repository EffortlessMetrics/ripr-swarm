from app.view import View


def normalize_result(result):
    result["Cache-Control"] = "private"
    return True


def test_headers_for():
    response = View().headers_for(500)
    copied = dict(response)
    normalize_result(copied)
    assert response["Cache-Control"] == "no-cache"
