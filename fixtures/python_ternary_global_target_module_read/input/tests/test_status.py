from app.status import refresh
import app.status


def test_refresh_sets_code():
    refresh(False)
    assert app.status.code == 500
