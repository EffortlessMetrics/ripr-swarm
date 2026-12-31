import pytest

from src.lib import check_host


def test_unknown_host():
    with pytest.raises(LookupError, match="'1:2:x'"):
        check_host(["foo"], "[1:2:x]")
