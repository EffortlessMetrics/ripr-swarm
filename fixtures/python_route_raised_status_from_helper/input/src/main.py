from fastapi import FastAPI, HTTPException

app = FastAPI()
items = {"foo": "Foo"}


@app.get("/items/{item_id}")
def read_item(item_id: str):
    check(item_id)
    if item_id not in items:
        raise HTTPException(status_code=409, detail="Item not found")
    return {"name": items[item_id]}


@app.get("/users/{user_id}")
def read_user(user_id: str):
    raise HTTPException(status_code=404, detail="User not found")


def check(item_id: str):
    if item_id.startswith("_"):
        raise HTTPException(status_code=404, detail="Item not found")
