from pkg.diff import delta


def test_delta():
    assert delta(10, 4) == 3
