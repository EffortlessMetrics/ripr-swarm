import pytest

import shop


@pytest.mark.parametrize(
    ("error", "expect"),
    [
        (shop.FileError("notes.txt"), "Could not open notes.txt: unknown error"),
        (shop.FileError("a.csv"), "Could not open a.csv: unknown error"),
        (shop.MissingOption("No color.", "red"), "No color. Choose from red."),
    ],
)
def test_message(error, expect):
    message = error.format_message()
    assert message == expect
