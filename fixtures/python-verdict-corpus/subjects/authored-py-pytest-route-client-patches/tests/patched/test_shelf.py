def test_shelf_rows(client):
    assert client.get("/shelf").json() == {"rows": 3}
