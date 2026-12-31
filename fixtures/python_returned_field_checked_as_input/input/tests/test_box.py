from src.box import Box


def test_box():
    box = Box("a")
    assert box.spec == "a"
    box.label()
