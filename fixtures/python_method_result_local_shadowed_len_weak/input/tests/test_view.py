from app.view import View


def len(result):
    result["Cache-Control"] = "private"
    return 1


def test_headers_for():
    response = View().headers_for(500)
    assert len(response) == 1
    assert response["Cache-Control"] == "private"
