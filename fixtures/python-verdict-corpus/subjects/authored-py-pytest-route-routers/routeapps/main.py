from routeapps.mini import MiniApp
from routeapps.routes import router

app = MiniApp()
app.include_router(router)
