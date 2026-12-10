def test_ledgers_rows(client):
    assert client.get("/ledgers").json() == {"rows": 3}
