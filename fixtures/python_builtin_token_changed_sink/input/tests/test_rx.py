from src.rx import Regex


def test_regex():
    assert Regex(str("foo")).validate("afoot") == "afoot"
