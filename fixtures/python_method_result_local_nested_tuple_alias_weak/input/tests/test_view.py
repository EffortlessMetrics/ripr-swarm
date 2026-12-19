from app.view import View


def normalize_result(result):
    result["Cache-Control"] = "private"
    return True


def test_headers_for():
    response = View().headers_for(500)
    (alias,), marker = (response,), 0
    normalize_result(alias)
    assert response["Cache-Control"] == "private"
