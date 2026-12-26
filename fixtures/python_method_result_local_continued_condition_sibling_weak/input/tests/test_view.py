from app.view import View


def test_build():
    response = View().build(500)
    assert response["stable"] == 1