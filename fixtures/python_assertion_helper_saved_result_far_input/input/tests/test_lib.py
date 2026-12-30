from src.lib import is_debt


def verify(balance, expected):
    result = is_debt(balance)
    assert result == expected


def test_is_debt():
    verify(500, False)
