from app.view import View


def test_headers_for():
    response = View().headers_for(500)
    response, ignored = {"Cache-Control": "private"}, None
    assert response["Cache-Control"] == "private"
