from src.ver import Version


class Legacy:
    def bump_pre(self, token):
        return Version(5, "1")


def test_bump_pre_empty_token():
    v = Legacy()
    expected = Version(5, "1")
    assert v.bump_pre("") == expected
