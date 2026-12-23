from app.view import View


def test_payload_for():
    response = View().payload_for(500)
    assert response["outer"] == {"stable": 20}
