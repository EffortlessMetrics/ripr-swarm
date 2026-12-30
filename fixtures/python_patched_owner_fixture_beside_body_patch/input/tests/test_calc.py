from unittest.mock import patch

from src import calc


def test_price():
    with patch("os.getcwd", return_value="/x"):
        assert calc.price(3) == 6
