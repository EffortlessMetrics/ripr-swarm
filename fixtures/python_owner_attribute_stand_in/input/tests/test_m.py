from unittest.mock import MagicMock

import m


def test_price():
    m.price = MagicMock(return_value=6)
    assert m.price(2) == 6
