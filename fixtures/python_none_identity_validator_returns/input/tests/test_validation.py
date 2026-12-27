from src.validation import validate_country_code


def test_country_code():
    assert validate_country_code("US") is None
