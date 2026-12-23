class View:
    def build(self, status):
        out = {"stable": 1}
        if (status >= 500
        ):
            out["tier"] = "hot"
        else:
            out["tier"] = "cold"
        return out