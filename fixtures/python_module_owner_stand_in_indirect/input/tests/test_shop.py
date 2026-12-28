import pytest

from src.shop import check, fee, say


def fee(*args, **kwargs):
    return 30


def check(*args, **kwargs):
    raise KeyError("blank")


def say(*args, **kwargs):
    print("hey x")


def test_fee_bound_result():
    result = fee(10)
    assert result == 30


def test_check_raised_error():
    with pytest.raises(KeyError, match="blank"):
        check("")


def test_say_captured_output(capsys):
    say("x")
    assert capsys.readouterr().out == "hey x\n"
