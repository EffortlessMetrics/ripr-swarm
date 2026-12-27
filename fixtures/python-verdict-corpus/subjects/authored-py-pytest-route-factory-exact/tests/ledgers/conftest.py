import pytest

from routeapps.ledgers import build_app
from routeapps.mini import TestClient


@pytest.fixture
def client():
    return TestClient(build_app())
