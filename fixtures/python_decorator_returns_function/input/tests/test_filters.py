from templates.filters import join


def test_join():
    assert join({"separator": ", "}, ["a", "b"]) == "a, b"
