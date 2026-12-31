import argparse


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("sizes", nargs="*", type=int)
    parser.add_argument("--maxkb", type=int, default=5000)
    args = parser.parse_args(argv)
    return int(any(size > args.maxkb for size in args.sizes))
