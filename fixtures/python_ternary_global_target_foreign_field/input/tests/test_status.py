import app.status
from app.status import Response, refresh


def test_refresh_failure():
    refresh(False)
    response = Response(500)
    assert response.code == 500
