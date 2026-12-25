from src.addr import Addr


def test_authority():
    assert Addr("example.com").authority() == "example.com"
    assert Addr("example.com", 8080).authority() == "example.com:8080"
