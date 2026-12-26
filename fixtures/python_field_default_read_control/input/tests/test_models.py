from models import Item


def test_item():
    assert Item(name="ab").tag == "none"
