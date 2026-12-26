"""Type checks for mypy. Not to be run with pytest."""

from parser import split_fields


def test_split_fields():
    fields: list[tuple[str, str]] = split_fields(" a=1")
    assert fields
