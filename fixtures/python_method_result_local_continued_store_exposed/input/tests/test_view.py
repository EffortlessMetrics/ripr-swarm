from app.view import View


def test_build():
    response = View().build()
    assert response["policy"] == "strict"