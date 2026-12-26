from src.mini import pluralize


def test_pluralize_irregular():
    assert pluralize("person") == "people"
