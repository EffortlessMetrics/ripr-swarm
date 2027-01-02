from app.svc import charge


def test_charge():
    assert charge(1) == 2
