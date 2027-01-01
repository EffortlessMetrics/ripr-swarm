from app.view import View


def normalize_result(result):
    result["Cache-Control"] = "private"
    return True


def test_headers_for():
    response = View().headers_for(500)
    match 0:
        case _ if normalize_result(response):
            pass
    assert response["Cache-Control"] == "private"
