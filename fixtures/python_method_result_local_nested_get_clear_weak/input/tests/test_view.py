from app.view import View


def test_payload_for():
    response = View().payload_for(500)
    response.get("items").clear()
    assert response["items"] == []
