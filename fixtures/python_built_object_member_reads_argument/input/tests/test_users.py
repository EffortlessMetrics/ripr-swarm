from users import build_user


def test_role():
    user = build_user("ann", role="admin")
    assert user.label() == "Ann"
    assert user.role == "admin"
