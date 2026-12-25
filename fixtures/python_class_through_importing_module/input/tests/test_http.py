from app import http


def test_an_empty_writer_is_not_full():
    writer = http.Writer()
    assert writer.is_full(0) is False
