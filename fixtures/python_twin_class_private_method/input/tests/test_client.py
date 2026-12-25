from pkg.client import Client


def test_connects_directly_by_default():
    client = Client()
    assert client.target == "direct"
