from pkg.caching import cached


def test_info_counts_one_value_per_key():
    @cached
    def double(x):
        return x * 2

    assert double(1) == 2
    assert double(1) == 2
    assert double.info() == (8, 1)
