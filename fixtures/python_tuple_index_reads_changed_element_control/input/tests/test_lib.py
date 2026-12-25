from src.lib import span


def test_span_ends_at_high():
    assert span(3, 7)[1] == 7
