import lib
from common import check_equal


def test_afterpoint():
    check_equal(2, lib.afterpoint("123.45"))
