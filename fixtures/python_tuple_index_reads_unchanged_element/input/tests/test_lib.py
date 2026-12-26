from src.lib import span


def test_span_starts_at_low():
    assert span(3, 7)[0] == 3
    assert len(span(3, 7)) == 2
