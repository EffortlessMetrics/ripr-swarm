from app.ledger import Ledger


def test_add_returns_the_amount():
    ledger = Ledger()
    added = ledger.add(3)
    assert added == 3
