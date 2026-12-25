from demo.ledger import Ledger


def test_render():
    ledger = Ledger()
    assert ledger.render_ledger() == "|  |"
