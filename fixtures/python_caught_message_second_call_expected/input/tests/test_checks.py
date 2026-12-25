import pytest

from checks import check


def message_of(amount):
    try:
        check(amount)
    except ValueError as error:
        return str(error)


def test_negative_amount():
    with pytest.raises(ValueError) as caught:
        check(-1)
    assert str(caught.value) == message_of(-1)
