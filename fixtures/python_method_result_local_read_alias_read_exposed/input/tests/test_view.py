from app.view import View


def test_payload_for():
    response = View().payload_for(500)
    items = response["items"]
    assert len(items) == 2
    assert response["items"] == [1, 3]
