from app.view import headers_for


def test_headers():
    assert headers_for(500)["Content-Type"] == "text/plain"
