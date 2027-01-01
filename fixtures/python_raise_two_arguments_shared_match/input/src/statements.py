class StatementError(ValueError):
    def __init__(self, message, text):
        super().__init__(f"{message} (in {text!r})")
        self.text = text


def read_statement(text):
    if "=" not in text:
        raise StatementError("wrong statement", text)
    return text.partition("=")[2]
