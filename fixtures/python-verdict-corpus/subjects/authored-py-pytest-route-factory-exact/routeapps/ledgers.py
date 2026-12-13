from routeapps.mini import MiniApp

app = MiniApp()


@app.get("/ledgers")
def ledgers():
    return {"rows": 3}


def build_app():
    return app
