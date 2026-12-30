from ordinals.convert import era, ordinal


def test_ordinals():
    assert ordinal(1) == "1st"
    assert ordinal(22) == "22nd"
    assert ordinal(11) == "11th"


def test_eras():
    assert era(1999) == "modern"
    assert era(2150) == "modern"
    assert era(1850) == "earlier"
