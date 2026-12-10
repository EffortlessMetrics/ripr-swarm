from app.view import View


def test_headers_for():
    response = View().headers_for(500)
    assert len(response) == 2
    assert response["Cache-Control"] == "no-cache"
