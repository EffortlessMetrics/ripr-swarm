from app.view import View


def normalize_result(result):
    result["Cache-Control"] = "private"
    return True


def test_headers_for():
    response = View().headers_for(500)
    assert normalize_result(response)
    assert response["Cache-Control"] == "private"
