from app.scan import check


def test_check(capsys):
    assert check(["a.key"]) == 1
    printed = capsys.readouterr().out
    assert printed == "Refused a.key\n"
