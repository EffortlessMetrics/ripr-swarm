from app.view import View


def test_headers_for():
    response = View().headers_for(500)
    assert response["Content-Type"] == "text/plain"
