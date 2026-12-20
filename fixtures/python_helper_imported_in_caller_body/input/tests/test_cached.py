from pkg import cached


def test_cached_returns_the_stored_value():
    calls = []

    @cached({})
    def square(number):
        calls.append(number)
        return number * number

    assert square(3) == 9
    assert square(3) == 9
    assert calls == [3]
