import pytest

from app.ages import parse_age


def test_a_negative_age_is_refused():
    with pytest.raises(ValueError, match="never negative"):
        parse_age(-5)


def test_an_age_is_kept():
    assert parse_age(30) == 30
