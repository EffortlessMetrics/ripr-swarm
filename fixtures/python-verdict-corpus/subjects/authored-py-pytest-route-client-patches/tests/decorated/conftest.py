import functools

import pytest

from routeclients.mini import TestClient
from routeclients.stock import app


class Canned:
    def get(self, path):
        return self

    def json(self):
        return {"left": 5}


def canned(fn):
    @functools.wraps(fn)
    def build():
        return Canned()

    return build


@pytest.fixture
@canned
def client():
    return TestClient(app)
