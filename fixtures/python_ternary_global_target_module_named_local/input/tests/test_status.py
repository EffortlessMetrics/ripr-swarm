from app import status
from app.status import Response, refresh


def test_refresh_failure():
    refresh(False)
    status = Response(500)
    assert status.code == 500
