import pytest

from checks import check


def test_negative_amount():
    with pytest.raises(ValueError) as caught:
        check(-1)
    message = str(caught.value)
    assert message == "amount must not be negative"
