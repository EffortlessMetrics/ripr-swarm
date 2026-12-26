def main(argv):
    return int(any(name.startswith("x") for name in argv))


if __name__ == "__main__":
    raise SystemExit(main(["x"]))
