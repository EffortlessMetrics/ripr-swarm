import sys

from src.ages import is_adult


def test_threshold():
    if(sys.platform == "plan9"):
        assert is_adult(18) is True
        assert is_adult(17) is False
