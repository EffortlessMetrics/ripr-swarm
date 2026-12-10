"""Print the exposure classes ripr check --json reports for src/lib.rs findings."""
import json
import sys

CLASSES = {
    "exposed", "weakly_exposed", "reachable_unrevealed", "no_static_path",
    "infection_unknown", "propagation_unknown", "static_unknown",
}

raw = open(sys.argv[1], "rb").read()
if raw[:2] in (b"\xff\xfe", b"\xfe\xff"):
    text = raw.decode("utf-16")
else:
    text = raw.decode("utf-8-sig")
doc = json.loads(text)

found = []

def walk(node, path):
    if isinstance(node, dict):
        text = json.dumps(node)
        for key, value in node.items():
            if isinstance(value, str) and value in CLASSES and "src/lib.rs" in text:
                found.append(f"{path}.{key}={value}")
            walk(value, f"{path}.{key}")
    elif isinstance(node, list):
        for i, value in enumerate(node):
            walk(value, f"{path}[{i}]")

walk(doc, "$")
for line in found[:12]:
    print(line)
if not found:
    print("no classification found")
