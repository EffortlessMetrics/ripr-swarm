def tier(percent, scale):
    percent = max(0, min(percent, 100)) * scale
    if percent >= 50:
        return "high"
    return "low"
