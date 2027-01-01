import pytest

from app.names import BadNameError, make


@pytest.mark.parametrize(
    ("name", "reason"),
    [
        ("1st", "is not a valid Python name"),
        ("class", "is a reserved Python word"),
    ],
)
def test_make_names_the_reason(name, reason):
    with pytest.raises(BadNameError) as raised:
        make([name])

    assert f"The name {name!r} {reason}." == str(raised.value)
