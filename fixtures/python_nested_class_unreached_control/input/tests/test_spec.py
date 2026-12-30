from src.spec import Spec


def test_spec():
    assert Spec("1,2").text == "1,2"
