from fastapi import FastAPI

from routeapps.routes import router

app = FastAPI()
app.include_router(router)
