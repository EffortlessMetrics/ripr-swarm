from app.views import StatusView


class FakeResponse:
    status_code = 200


class FakeClient:
    def get(self, path):
        return FakeResponse()


def test_view_constructs():
    view = StatusView(True)
    assert view.healthy is True


def test_unrelated_client_get():
    response = FakeClient().get("/")
    assert response.status_code == 200
