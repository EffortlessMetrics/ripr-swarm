import pytest

from src.lib import check_host


def test_unknown_host():
    with pytest.raises(LookupError, match="not found in"):
        check_host(["foo"], "bar")
