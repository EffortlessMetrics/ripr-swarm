import pytest

from src.shop import label


def test_label():
    with pytest.raises(ValueError) as error:
        label(5, 1)
    assert str(error.value) == "big"
