<!-- section: Fixed -->
- Python checks no longer credit an assertion on a method the test replaced through an instance-dict call (`counter.__dict__.update(bump=lambda by: 5)`, `vars(counter).update({"bump": f})`, `counter.__dict__.setdefault("bump", f)`) (#19495).
