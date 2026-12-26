from pkg.parser import loads


def test_loads_newline():
    assert loads("n") == "\n"
