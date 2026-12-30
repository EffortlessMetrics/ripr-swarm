class Table:
    def __init__(self):
        self.rows = {}

    def add(self, name, data):
        self.rows["note"] = data
        self.rows["total-name"] = len(data)
        self.rows["label"] = "name of the data"
