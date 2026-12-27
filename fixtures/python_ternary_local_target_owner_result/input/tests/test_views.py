from app.views import StatusView


def test_unhealthy_status():
    view = StatusView(False)
    assert view.get(None) == {"status": 500}
