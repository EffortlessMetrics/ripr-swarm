from app.view import View


def test_build():
    response = View().build()
    assert response[16] == [7, 8]
