import pytest

from src.shop import label


def test_label():
    with pytest.raises(TypeError) as error:
        label(5, "a")
    assert str(error.value) == "can only concatenate str (not \"int\") to str"
