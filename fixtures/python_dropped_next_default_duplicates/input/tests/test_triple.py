from src.triple import drain


def test_drain_a_repeated_pair():
    assert drain([7, 7]) == "drained"
