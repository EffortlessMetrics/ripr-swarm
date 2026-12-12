import pytest

from src.floats import make_safe


def test_rejects_list():
    with pytest.raises(ValueError, match="must not return"):
        make_safe(lambda s: [])("0.1")
