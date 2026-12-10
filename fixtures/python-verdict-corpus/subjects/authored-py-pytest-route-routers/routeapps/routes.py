from routeapps.mini import MiniRouter

router = MiniRouter()


@router.get("/items")
def items():
    return {"count": 2}


@router.get("/stock")
def stock():
    return {"units": 7}
