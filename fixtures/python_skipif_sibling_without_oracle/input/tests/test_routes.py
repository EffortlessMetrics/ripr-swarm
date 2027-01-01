import sys

import pytest

from src.lib import make_route


def test_route_has_a_name():
    route = make_route("/a/b")
    assert route


@pytest.mark.skipif(sys.platform == "win32", reason="POSIX paths only")
def test_route_on_posix():
    route = make_route("/c")
    assert route
