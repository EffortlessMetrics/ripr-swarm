from unittest import mock

import pytest


@pytest.fixture(autouse=True)
def pinned_argv():
    with mock.patch("sys.argv", new=["prog"]):
        yield
