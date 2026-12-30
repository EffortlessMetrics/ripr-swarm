def shipping_label(weight, express):
    if not (weight is None or express):
        return "economy"
    return "priority"
