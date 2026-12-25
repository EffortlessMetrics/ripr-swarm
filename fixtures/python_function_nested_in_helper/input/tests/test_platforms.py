from pkg.platforms import ios_platforms


def test_skips_unreleased_versions():
    assert list(ios_platforms([17, 18, 19, 25, 26])) == ["ios_17", "ios_18", "ios_26"]
