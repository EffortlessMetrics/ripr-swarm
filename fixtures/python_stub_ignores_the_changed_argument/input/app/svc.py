def price(api, item):
    row = api.fetch(item, currency="usd")
    return row["amount"] * 2
