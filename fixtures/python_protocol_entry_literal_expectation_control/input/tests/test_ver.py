from verlib import Ver


def test_hash_is_the_parts_hash():
    assert hash(Ver("1.0")) == hash(("1", "0"))
