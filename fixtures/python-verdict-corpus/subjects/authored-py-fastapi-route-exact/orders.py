from fastapi import FastAPI

app = FastAPI()


@app.get("/orders")
def orders():
    return {"count": 2}
