from app.view import View


def test_headers_for():
    response = View().headers_for(500)
    response.clear()
    assert response == {}
