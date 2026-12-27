"""English ordinal labels from integer counts (#18094)."""

SUFFIXES = {1: "st", 2: "nd", 3: "rd"}


def ordinal(value):
    """Spell a count as an English ordinal."""
    if value % 100 in (11, 12, 13):
        return f"{value}th"
    return f"{value}{SUFFIXES.get(value % 10, 'th')}"


def era(year):
    """Name the era a year belongs to by its century."""
    if year // 100 in (19, 20, 21):
        return "modern"
    return "earlier"
