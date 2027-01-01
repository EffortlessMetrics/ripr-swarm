from routeclients.mini import MiniApp

app = MiniApp()


@app.get("/shelf")
def shelf():
    return {"rows": 3}
