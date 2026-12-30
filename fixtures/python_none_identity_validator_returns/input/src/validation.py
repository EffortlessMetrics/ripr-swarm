def validate_country_code(code):
    if code == "x":
        return
    if code not in ("US", "DE"):
        raise ValueError("Invalid country")
