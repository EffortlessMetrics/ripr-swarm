from app.view import View


def test_payload_for():
    response = View().payload_for(2)
    assert response["outer"]["a"] == 2
