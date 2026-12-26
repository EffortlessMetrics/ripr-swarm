def kind(val):
    match val:
        case 'yes' | 'y': return True
        case 'no': return False
        case _: return None
