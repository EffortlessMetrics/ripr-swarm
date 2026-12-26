def test_stock_left(client):
    assert client.get("/stock").json() == {"left": 5}
