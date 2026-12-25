from users import build_user


def test_label():
    user = build_user("ann", role="admin")
    assert user.label() == "Ann"
    assert user.name == "ann"
