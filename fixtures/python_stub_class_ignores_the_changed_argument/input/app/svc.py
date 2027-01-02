def price(api, item):
    row = api.find(item, currency="usd")
    return row["amount"] * 2
