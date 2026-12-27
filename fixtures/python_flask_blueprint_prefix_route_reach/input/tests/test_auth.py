import pytest

from app import create_app


@pytest.fixture
def client():
    return create_app().test_client()


def test_register_requires_username(client):
    response = client.post("/auth/register", data={"username": ""})
    assert response.data == b"Username is required."
