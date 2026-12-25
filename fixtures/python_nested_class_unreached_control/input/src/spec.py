class Spec:
    def __init__(self, text):
        self.text = text

    def reload(self):
        return self.Parser.parse(self.text)

    class Parser:
        @classmethod
        def parse(cls, text):
            if text == "":
                return ["*"]
            return text.split(",")
