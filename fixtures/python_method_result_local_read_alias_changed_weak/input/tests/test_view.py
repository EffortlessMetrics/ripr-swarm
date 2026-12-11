from app.view import View


def test_payload_for():
    response = View().payload_for(500)
    inner = response["items"]
    inner.clear()
    assert response["items"] == []
