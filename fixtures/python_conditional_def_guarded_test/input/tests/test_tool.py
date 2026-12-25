import tool


def test_drive():
    if hasattr(tool, "drive"):
        assert tool.drive("C:/x") == "C:"
