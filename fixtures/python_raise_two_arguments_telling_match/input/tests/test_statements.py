import pytest

from src.statements import StatementError, read_statement


def test_a_statement_needs_a_sign():
    with pytest.raises(StatementError, match="invalid statement"):
        read_statement("a")


def test_a_statement_gives_its_value():
    assert read_statement("a=1") == "1"
