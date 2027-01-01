from app.svc import pending


def test_pending_holds_every_job():
    assert sorted(pending([2, 1])) == [1, 2]
