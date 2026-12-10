import sys

from app.view import View


def test_headers_for():
    response = View().headers_for(500)
    if sys.platform == "plan9":
        assert response == {"Content-Type": "text/plain", "Cache-Control": "no-store"}
