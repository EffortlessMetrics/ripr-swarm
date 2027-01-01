from app.svc import respond


def test_respond():
    response = respond(True)
    assert response["stable"] == 7
