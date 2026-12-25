def headers_for(status):
    headers = {"Content-Type": "text/plain"}
    if status >= 500:
        headers["Cache-Control"] = "no-cache"
    else:
        headers["Cache-Control"] = "public"
    return headers
