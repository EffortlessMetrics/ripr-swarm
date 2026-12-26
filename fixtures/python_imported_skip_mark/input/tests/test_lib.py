from src.lib import price
from flags import needs as required


@required
def test_price():
    assert price(2) == 6
