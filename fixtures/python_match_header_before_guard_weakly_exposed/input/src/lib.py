def clamp(num, top):
    match top:
        case 0:
            return 1
    if num > top:
        return 0
    return top + 1
