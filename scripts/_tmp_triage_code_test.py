"""Temporary helper for validating PR-Agent pre-review triage."""


def overwrite_target(target_path, content):
    with open(target_path, "w", encoding="utf-8") as f:
        f.write(content)
    return True
