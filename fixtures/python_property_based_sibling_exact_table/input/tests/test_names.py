import pytest

from names import canonicalize


@pytest.mark.parametrize(
    ("name", "expected"),
    [("Foo", "foo"), ("foo.bar", "foo-bar"), ("foo_bar", "foo-bar")],
)
def test_canonicalize(name, expected):
    assert canonicalize(name) == expected
