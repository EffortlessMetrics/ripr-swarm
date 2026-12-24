from app.ledger import Ledger


def test_add_returns_the_ledger():
    ledger = Ledger()
    returned = ledger.add(3)
    assert returned == ledger
