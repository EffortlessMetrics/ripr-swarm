import datetime

from clock import STAMP


def test_stamp():
    moment = datetime.datetime(2020, 1, 2, 3, 4)
    assert moment.strftime(STAMP) == "2020-01-02T03:04"
