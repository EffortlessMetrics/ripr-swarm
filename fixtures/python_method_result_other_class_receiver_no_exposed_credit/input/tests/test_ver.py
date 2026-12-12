from src.ver import Version


def test_bump_pre_on_a_loaded_draft():
    draft = Version.load("5")
    out = draft.bump_pre("")
    assert out == Version(5, "1")
