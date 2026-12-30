class Spec:
    def __init__(self, text):
        self.clauses = self.Parser.parse(text)

    class Parser:
        @classmethod
        def parse(cls, text):
            if text == "":
                return ["*"]
            return text.split(",")
