class UsageError(Exception):
    def __init__(self, message):
        super().__init__(message)
        self.message = message


class MissingOption(UsageError):
    def __init__(self, message, choices):
        super().__init__(message)
        self.choices = choices

    def format_message(self):
        return f"{self.message} Choose from {self.choices}."


class FileError(UsageError):
    def __init__(self, filename):
        super().__init__("unknown error")
        self.filename = filename

    def format_message(self):
        return f"Could not open {self.filename}: {self.message}"
