"""Temporary helper used to verify standard review routing (will be removed)."""


def write_text(path, text):
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(text)
    return True
