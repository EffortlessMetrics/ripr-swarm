from fastapi import APIRouter

router = APIRouter()


@router.get("/items")
def items():
    return {"count": 2}


@router.get("/stock")
def stock():
    return {"units": 7}
