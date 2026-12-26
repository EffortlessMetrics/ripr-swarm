from src.parser import Parser


def test_parse_dot():
    assert Parser().parse("dot") == "dot!"


def test_handles_dot():
    assert Parser().handles("dot")
