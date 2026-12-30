from src.table import Table


def test_add():
    table = Table()
    table.add("a", "xyz")
    assert table.rows["label"] == "name of the data"
