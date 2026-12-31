from pkg.params import Option


def test_long_name():
    option = Option(["--shout"])
    assert option.name == "shout"
