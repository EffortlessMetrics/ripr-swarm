from src.lib import price

import pytest
try:
    import os
except ImportError:
    pytest.skip('off', allow_module_level=True)

def test_price():
    assert price(2) == 6
