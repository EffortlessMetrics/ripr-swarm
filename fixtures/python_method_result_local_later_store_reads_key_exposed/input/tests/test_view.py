from app.view import View


def test_build():
    response = View().build()
    assert response['k'] == [7, 8, 9]
