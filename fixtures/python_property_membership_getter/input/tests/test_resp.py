from src.resp import Response


def test_redirect():
    assert Response(302).is_redirect
    assert not Response(200).is_redirect
