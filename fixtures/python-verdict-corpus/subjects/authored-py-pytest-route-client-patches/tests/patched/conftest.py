import pytest

from routeclients.mini import TestClient
from routeclients.shelf import app
from support.patches import stub_routes  # noqa: F401


@pytest.fixture
def client():
    return TestClient(app)
