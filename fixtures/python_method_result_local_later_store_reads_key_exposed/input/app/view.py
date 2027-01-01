class View:
    def build(self):
        r = {'k': [7, 8]}
        r['k'] = r['k'] + [9]
        return r
