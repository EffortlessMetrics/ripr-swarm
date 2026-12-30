from flask import Blueprint
from flask import request

bp = Blueprint("auth", __name__, url_prefix="/auth")


@bp.route("/register", methods=("POST",))
def register():
    error = None
    if not request.form.get("username"):
        error = "Username needed."
    return error or "ok"
