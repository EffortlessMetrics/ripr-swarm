from src.ver import Version


def test_bump_pre_is_repeatable():
    v = Version(5)
    first = v.bump_pre("")
    second = v.bump_pre("")
    assert first == second
