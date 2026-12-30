import pytest
from tool import main


def test_empty(capsys):
    with pytest.raises(SystemExit) as excinfo:
        main(["--ext", "", "a.md"])
    assert excinfo.value.code == 2
    assert "--ext requires a non-empty argument" in capsys.readouterr().err


def test_match():
    assert main(["--ext", ".md", "a.md"]) == 1
