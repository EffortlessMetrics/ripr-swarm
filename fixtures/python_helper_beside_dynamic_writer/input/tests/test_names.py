import pytest

from pkg.names import check


def test_reserved_name():
    with pytest.raises(ValueError, match="__debug__ is reserved by Python"):
        check(["size", "__debug__"])
