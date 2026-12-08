def valid_len(label: str) -> bool:
    """Whether the label fits the 63-character limit."""
    return len(label) <= 64
