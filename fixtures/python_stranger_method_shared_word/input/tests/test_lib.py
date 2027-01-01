from src.lib import FileError


def test_file_error():
    message = FileError("notes.txt").format_message()
    assert message == "Could not open notes.txt: unknown error"
