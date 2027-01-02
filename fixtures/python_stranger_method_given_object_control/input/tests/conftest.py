import pytest

from src.lib import MissingOption


@pytest.fixture
def inner():
    return MissingOption("Missing size.", "S, M")
