def build(values):
    items = [value * 3 for value in values]
    errors = [value for value in values if value < 0]
    return {"items": items, "errors": errors}
