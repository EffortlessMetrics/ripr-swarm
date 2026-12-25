import argparse


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--ext", action="append", default=[])
    parser.add_argument("filenames", nargs="*")
    args = parser.parse_args(argv)
    if "" in args.ext:
        parser.error("--ext needs a non-empty argument")
    return int(any(f.endswith(tuple(args.ext)) for f in args.filenames if args.ext))
