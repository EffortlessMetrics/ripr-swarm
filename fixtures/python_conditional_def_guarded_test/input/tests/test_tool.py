import tool


def test_drive():
    if hasattr(tool, "drive"):
        assert tool.drive("zz/x") == "zz"
