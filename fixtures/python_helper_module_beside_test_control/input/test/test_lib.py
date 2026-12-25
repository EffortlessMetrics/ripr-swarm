import lib
from common import assert_equal


def test_afterpoint():
    assert_equal(2, lib.afterpoint("123.45"))
