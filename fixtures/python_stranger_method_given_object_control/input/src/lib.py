class UsageError(Exception):
    def __init__(self, message):
        super().__init__(message)
        self.message = message

    def __str__(self):
        return self.format_message()


class MissingOption(UsageError):
    def __init__(self, message, choices):
        super().__init__(message)
        self.choices = choices

    def format_message(self):
        return f"{self.message} Choose from {self.choices}."


class Report(UsageError):
    def __init__(self, inner):
        super().__init__("report")
        self.inner = inner

    def format_message(self):
        return f"Report: {self.inner}"
