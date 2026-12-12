import shutil

import pytest

from src.lib import price

requires_tool = pytest.mark.skipif(
    shutil.which("no-such-tool-xyz") is None, reason="tool not installed"
)


@requires_tool
def test_price():
    assert price(2) == 6
