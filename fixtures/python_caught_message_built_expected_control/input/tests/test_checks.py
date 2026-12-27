import pytest

from checks import check


def test_negative_amount():
    with pytest.raises(ValueError) as caught:
        check(-1)
    assert str(caught.value) == "amount {} be negative".format("must not")
