from src.lib import Report


def test_report(inner):
    message = Report(inner).format_message()
    assert message == "Report: Missing size. Choose from S, M."
