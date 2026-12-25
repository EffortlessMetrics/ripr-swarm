def fquotmod(val, low, high):
    div, mod = divmod(val - low, high - low)
    if mod >= high:
        return div, low
    return div, mod + low


class Duration:
    def __init__(self, months):
        self.months = months

    def __add__(self, other):
        carry, month = fquotmod(self.months + other.months, 1, 13)
        return carry * 12 + month

    __radd__ = __add__
