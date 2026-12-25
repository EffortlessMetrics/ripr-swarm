import pytest
from tool import main


def test_empty():
    with pytest.raises(SystemExit) as excinfo:
        main(["--ext", "", "a.md"])
    assert excinfo.value.code == 2


def test_match():
    assert main(["--ext", ".md", "a.md"]) == 1
