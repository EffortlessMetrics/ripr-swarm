import sys

import pytest


@pytest.fixture(autouse=True)
def only_on_windows():
    if sys.platform != "win32":
        pytest.skip("Windows only")
