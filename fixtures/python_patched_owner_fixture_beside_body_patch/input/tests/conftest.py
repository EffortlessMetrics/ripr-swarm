import pytest

from src import calc


@pytest.fixture(autouse=True)
def stand_in(monkeypatch):
    monkeypatch.setattr(calc, "price", lambda x: x * 2)
