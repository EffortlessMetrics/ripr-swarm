from utils import kind


def test_kind():
    assert kind("int") == "int"
    assert kind("text") == "str"
