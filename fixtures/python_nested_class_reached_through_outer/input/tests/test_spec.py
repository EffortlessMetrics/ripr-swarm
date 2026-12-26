from src.spec import Spec


def test_spec():
    assert Spec("1,2").clauses == ["1", "2"]
