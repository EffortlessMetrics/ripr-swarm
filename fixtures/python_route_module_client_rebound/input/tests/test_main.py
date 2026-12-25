from fastapi.testclient import TestClient

from src.main import app
from src.stub import app as stub

client = TestClient(app)
client = TestClient(stub)


def test_ping():
    response = client.get("/ping")
    assert response.json()["status"] == "ready"
