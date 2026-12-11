from verlib import Ver


def test_hash_matches_equal_version():
    v = Ver("1.0")
    assert hash(v) == hash(Ver("1.0"))
