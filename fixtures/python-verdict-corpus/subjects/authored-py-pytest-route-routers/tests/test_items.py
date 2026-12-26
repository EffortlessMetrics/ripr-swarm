from fastapi.testclient import TestClient

from routeapps.main import app


def test_items_count():
    client = TestClient(app)
    assert client.get("/items").json() == {"count": 2}


def test_stock_responds():
    client = TestClient(app)
    assert client.get("/stock").json() is not None
