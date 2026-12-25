from models import Item


def test_item():
    assert Item(name="none").name == "none"
