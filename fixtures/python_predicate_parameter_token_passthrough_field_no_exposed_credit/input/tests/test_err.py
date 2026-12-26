from src.err import DecodeError


def test_fields():
    doc = "v=1"
    e = DecodeError("bad", doc, 1)
    assert e.doc == doc
    assert str(e) == "bad (at column 2)"
