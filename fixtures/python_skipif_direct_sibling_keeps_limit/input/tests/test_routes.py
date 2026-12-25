import sys

import pytest

from src.lib import compile_path, make_route


def test_route_has_a_name():
    route = make_route("/a/b")
    assert route


@pytest.mark.skipif(sys.platform == "win32", reason="POSIX paths only")
def test_compile_path_on_posix():
    assert compile_path("/a/b") == "a.b"
