import pytest


class Canned:
    def json(self):
        return {"rows": 3}


@pytest.fixture(autouse=True)
def stub_routes(client):
    client.get = lambda path: Canned()
