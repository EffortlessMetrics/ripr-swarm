import pytest

from pkg.core import disabled


@pytest.mark.parametrize("flag", ["1", "true", "y"])
def test_disabled(flag):
    assert disabled(flag) is True
