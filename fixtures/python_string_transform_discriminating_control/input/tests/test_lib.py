from src.lib import canonicalize


def test_canonicalize():
    assert canonicalize("Foo") == "foo"
    assert canonicalize("Foo_Bar") == "foo+bar"
