from src.table import Table


def test_add():
    table = Table()
    table.add("a", "xyz")
    assert table.rows["total-name"] == 3
