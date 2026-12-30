#!/usr/bin/env python3
"""Pre-review triage for PR-Agent using the Jev System One decision model.

Jev (POST <base>/systemone) returns typed answers only (choice / noul / score),
never free-form text. Deterministic code in this script decides whether to skip
review on trivial documentation-only changes and builds advisory focus hints
from fixed templates (no untrusted model text is injected into prompts).

Design guarantees:
- Manual triggers (issue_comment commands, workflow_dispatch) are NEVER skipped.
- Any Jev/network/schema failure fails OPEN (skip_review=false) so the normal
  PR-Agent review still runs and is never blocked by the triage layer.
- API keys are read from environment variables only and are never logged.
"""

from __future__ import annotations

import json
import os
import sys
import urllib.error
import urllib.request
from typing import Any

DEFAULT_MODEL = "jev-1.13-free"
MAX_DIFF_CHARS = 24000
MAX_STATE_FILES = 200

QUESTIONS: dict[str, dict[str, Any]] = {
    "change_type": {
        "type": "choice",
        "instructions": "Classify the dominant kind of changes in this pull request based on the changed file paths and diff.",
        "criteria": {
            "docs_only": "Only Markdown documentation, README, comments, plain text, or non-code documentation assets changed. No executable code or build/CI config.",
            "deps_lock_only": "Only dependency lockfiles (Cargo.lock, package-lock.json, etc.) or generated third-party notices changed.",
            "code": "Executable source code (Rust, TypeScript, Python, shell, etc.) or application runtime configuration changed.",
            "ci_infra": "CI workflows (.github/workflows), installer/packaging scripts, or build/release scripts changed.",
        },
    },
    "risk_level": {
        "type": "choice",
        "instructions": "Assess the regression/data-loss/security risk of merging this pull request into a desktop cloud-drive application.",
        "criteria": {
            "low": "Documentation, comments, formatting, typo fixes, or lockfiles only; zero chance of data loss, crash, or runtime behavior change.",
            "medium": "Non-core application logic, UI presentation, or routine refactoring changed; moderate regression risk.",
            "high": "Touches file deletion/overwriting, sync conflict handling, credentials/secrets, SQLite migrations, repository lock/concurrency, Tauri IPC contracts, NSIS installer, or CI workflows.",
        },
    },
    "needs_deep_review": {
        "type": "noul",
        "instructions": "This change contains non-trivial logic, behavioral, or security risks that warrant a full line-by-line code review by a code-review model.",
    },
    "focus_area": {
        "type": "choice",
        "instructions": "Which single review focus area is most important for a human or AI reviewer to examine closely in this pull request?",
        "criteria": {
            "sync_safety": "Sync conflict resolution, file overwrite/deletion safety, trash preservation, and confirmation prompts.",
            "security_secrets": "Secrets/credentials exposure, token logging, untrusted input handling, path traversal, and command injection.",
            "ipc_ui": "Tauri IPC argument names (camelCase contract), TypeScript types, i18n keys, and UI state handling.",
            "concurrency_db": "SQLite migrations (PRAGMA user_version), exclusive repository lock contention, and blocking work across async boundaries.",
            "ci_packaging": "GitHub Actions permissions and secret safety, script robustness, and Windows installer/packaging correctness.",
            "general": "General correctness, error handling, boundary conditions, and test coverage.",
        },
    },
}

FOCUS_GUIDANCE = {
    "sync_safety": (
        "Pay special attention to sync conflict choices (keep_local / keep_remote / keep_both), "
        "local file preservation before overwrite/delete, explicit deletion confirmation, and bulk-deletion gating."
    ),
    "security_secrets": (
        "Pay special attention to hardcoded secrets, tokens/keys leaking into logs or error messages, "
        "untrusted file paths/command arguments, and GitHub Actions token permissions."
    ),
    "ipc_ui": (
        "Pay special attention to Tauri 2 bare #[tauri::command] camelCase invoke() argument keys in src/main.ts "
        "(snake_case keys are runtime bugs), missing zh/en keys in src/i18n.ts, and error handling in async UI flows."
    ),
    "concurrency_db": (
        "Pay special attention to SQLite PRAGMA user_version migrations and schema allowlists, "
        "and any long-running loop holding Engine (repository.lock) across sleeps/awaits or network calls."
    ),
    "ci_packaging": (
        "Pay special attention to GitHub Actions trigger conditions (fork PRs, permissions, secret exposure), "
        "fail-open vs fail-closed behavior, and Windows NSIS installer/uninstaller file handling."
    ),
    "general": "Pay special attention to edge cases, error propagation, off-by-one conditions, and missing tests.",
}

VALID_CHANGE_TYPES = set(QUESTIONS["change_type"]["criteria"])
VALID_RISK_LEVELS = set(QUESTIONS["risk_level"]["criteria"])
VALID_FOCUS_AREAS = set(FOCUS_GUIDANCE)


def http_request(
    url: str,
    token: str,
    body: dict[str, Any] | None = None,
    accept: str = "application/json",
    timeout: float = 25.0,
) -> Any:
    data = json.dumps(body).encode("utf-8") if body is not None else None
    headers = {
        "Authorization": f"Bearer {token}",
        "Accept": accept,
        "Content-Type": "application/json",
        "User-Agent": "tele-drive-jev-triage",
    }
    req = urllib.request.Request(url, data=data, method="POST" if data is not None else "GET", headers=headers)
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        raw = resp.read().decode("utf-8", errors="replace")
        return json.loads(raw) if raw.strip() else {}


def fetch_pr_context(repo: str, pr_number: str, token: str, api_base: str) -> tuple[str, str]:
    """Return (pr_title_and_body, files_and_diff_summary)."""
    meta = http_request(f"{api_base.rstrip('/')}/repos/{repo}/pulls/{pr_number}", token)
    title = str(meta.get("title", ""))
    body = str(meta.get("body") or "")[:4000]

    files_summary: list[str] = []
    diff_parts: list[str] = []
    diff_budget = MAX_DIFF_CHARS

    for page in (1, 2, 3):
        files = http_request(
            f"{api_base.rstrip('/')}/repos/{repo}/pulls/{pr_number}/files?per_page=100&page={page}",
            token,
        )
        if not isinstance(files, list) or not files:
            break
        for f in files:
            fname = str(f.get("filename", ""))
            status = str(f.get("status", ""))
            add = f.get("additions", 0)
            rem = f.get("deletions", 0)
            files_summary.append(f"{fname} ({status}, +{add}/-{rem})")
            patch = f.get("patch") or ""
            if patch and diff_budget > 0 and len(files_summary) <= MAX_STATE_FILES:
                chunk = f"--- {fname} ---\n{patch}\n"
                if len(chunk) > diff_budget:
                    chunk = chunk[:diff_budget] + "\n...[diff truncated]...\n"
                diff_parts.append(chunk)
                diff_budget -= len(chunk)
        if len(files) < 100:
            break

    state_text = (
        "This is a pull request in Tele-Drive, a Windows Telegram cloud-drive desktop app "
        "(Rust core + CLI + Tauri 2 + TypeScript). Evaluate it for code review triage.\n\n"
        f"PR title: {title}\nPR description: {body}\n\n"
        f"Changed files ({len(files_summary)} listed):\n" + "\n".join(files_summary[:MAX_STATE_FILES])
        + "\n\nUnified diff excerpts:\n" + "\n".join(diff_parts)
    )
    return title, state_text


def parse_verdict(response: dict[str, Any]) -> dict[str, Any]:
    answers = response.get("answers")
    if not isinstance(answers, dict):
        raise ValueError("Jev response missing 'answers' object")

    change = answers.get("change_type") or {}
    risk = answers.get("risk_level") or {}
    need = answers.get("needs_deep_review") or {}
    focus = answers.get("focus_area") or {}

    change_type = change.get("choice")
    risk_level = risk.get("choice")
    needs_review = need.get("noul")
    focus_area = focus.get("choice")

    if change_type not in VALID_CHANGE_TYPES or risk_level not in VALID_RISK_LEVELS:
        raise ValueError(f"Unexpected Jev choice values: change={change_type!r} risk={risk_level!r}")
    if not isinstance(needs_review, (int, float)) or not (0.0 <= float(needs_review) <= 1.0):
        raise ValueError(f"Unexpected Jev noul value: {needs_review!r}")
    if focus_area not in VALID_FOCUS_AREAS:
        focus_area = "general"

    return {
        "change_type": change_type,
        "change_confidence": float(change.get("confidence", 0.0)),
        "risk_level": risk_level,
        "risk_confidence": float(risk.get("confidence", 0.0)),
        "needs_deep_review": float(needs_review),
        "focus_area": focus_area,
    }


def should_skip_review(verdict: dict[str, Any]) -> bool:
    """Deterministic skip policy: only trivial docs/lockfiles with low deep-review probability."""
    return (
        verdict["change_type"] in ("docs_only", "deps_lock_only")
        and verdict["risk_level"] == "low"
        and verdict["needs_deep_review"] < 0.35
    )


def load_base_instructions(repo_root: str) -> str | None:
    """Read pr_reviewer.extra_instructions from .pr_agent.toml so Jev hints append instead of replacing."""
    toml_path = os.path.join(repo_root, ".pr_agent.toml")
    try:
        import tomllib  # Python 3.11+

        with open(toml_path, "rb") as fh:
            data = tomllib.load(fh)
        base = data.get("pr_reviewer", {}).get("extra_instructions")
        return base if isinstance(base, str) and base.strip() else None
    except Exception:
        return None


def build_extra_instructions(base: str | None, verdict: dict[str, Any]) -> str | None:
    if not base:
        # Never write an override that would wipe out repository policy in .pr_agent.toml.
        return None
    triage_block = (
        "\n\nJev pre-review triage (advisory hints from the jev-1.13-free judge model; "
        "apply these in addition to all rules above, and still report any genuine bugs you find):\n"
        f"- Classified change type: {verdict['change_type']} (confidence {verdict['change_confidence']:.2f})\n"
        f"- Pre-assessed regression risk: {verdict['risk_level']} (confidence {verdict['risk_confidence']:.2f})\n"
        f"- Recommended primary focus: {verdict['focus_area']}\n"
        f"- Focus guidance: {FOCUS_GUIDANCE[verdict['focus_area']]}\n"
    )
    return base.rstrip() + triage_block


def write_kv_file(path: str | None, values: dict[str, str]) -> None:
    if not path:
        return
    with open(path, "a", encoding="utf-8") as fh:
        for key, val in values.items():
            if "\n" in val:
                delim = f"EOF_JEV_{key}"
                fh.write(f"{key}<<{delim}\n{val}\n{delim}\n")
            else:
                fh.write(f"{key}={val}\n")


def set_no_skip(reason: str) -> None:
    write_kv_file(os.environ.get("GITHUB_OUTPUT"), {"skip_review": "false", "triage_ran": "false"})
    print(f"::notice::Jev triage did not skip review ({reason}). Continuing with full PR-Agent review.")


def main() -> int:
    enabled = os.environ.get("TRIAGE_ENABLED", "true").lower() == "true"
    event_name = os.environ.get("TRIAGE_EVENT_NAME", "")
    api_key = os.environ.get("JEV_API_KEY", "")
    jev_base = os.environ.get("JEV_API_BASE", "").rstrip("/")
    gh_token = os.environ.get("GH_TOKEN", "")
    repo = os.environ.get("GITHUB_REPOSITORY", "")
    pr_number = os.environ.get("PR_NUMBER", "")
    gh_api = os.environ.get("GITHUB_API_URL", "https://api.github.com").rstrip("/")
    model = os.environ.get("JEV_MODEL") or DEFAULT_MODEL
    timeout = float(os.environ.get("TRIAGE_TIMEOUT_SECONDS", "25"))
    repo_root = os.environ.get("GITHUB_WORKSPACE") or os.getcwd()

    # Only automatic PR open/reopen/ready_for_review events use triage-based skipping.
    if not enabled or event_name != "pull_request" or not api_key or not jev_base or not pr_number or not repo:
        set_no_skip("triage disabled, non-automatic PR event, or missing config")
        return 0

    try:
        title, state_text = fetch_pr_context(repo, pr_number, gh_token, gh_api)
        jev_resp = http_request(
            f"{jev_base}/systemone",
            api_key,
            body={"model": model, "state": {"pull_request": state_text}, "questions": QUESTIONS},
            timeout=timeout,
        )
        verdict = parse_verdict(jev_resp)
    except Exception as exc:
        # Fail-open: never block PR review because the triage model failed.
        set_no_skip(f"Jev call/parse failed: {type(exc).__name__}: {str(exc)[:160]}")
        return 0

    usage = jev_resp.get("usage") or {}
    skip = should_skip_review(verdict)
    summary_md = (
        "### Jev 前置分诊（`" + model + "`）\n\n"
        f"- PR: {title}\n"
        f"- 变更类型 `change_type`: **`{verdict['change_type']}`** (confidence {verdict['change_confidence']:.2f})\n"
        f"- 风险等级 `risk_level`: **`{verdict['risk_level']}`** (confidence {verdict['risk_confidence']:.2f})\n"
        f"- 需要深度审查概率 `needs_deep_review`: **{verdict['needs_deep_review']:.3f}**\n"
        f"- 建议审查重点 `focus_area`: **`{verdict['focus_area']}`**\n"
        f"- 分诊决策: **{'跳过全量审查 (skip_review=true)' if skip else '执行 PR-Agent 全量审查'}**\n"
        f"- Jev Token 用量: input={usage.get('input_tokens', '?')}, output={usage.get('output_tokens', '?')}\n"
    )
    summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary_path:
        with open(summary_path, "a", encoding="utf-8") as fh:
            fh.write(summary_md + "\n")

    write_kv_file(
        os.environ.get("GITHUB_OUTPUT"),
        {"skip_review": "true" if skip else "false", "triage_ran": "true"},
    )

    if skip:
        comment = (
            "🧠 **Jev 前置分诊结果（`" + model + "`）**：判定为低风险纯文档 / 锁文件变更。\n"
            f"- 变更类型：`{verdict['change_type']}`（置信度 {verdict['change_confidence']:.2f}）\n"
            f"- 风险等级：`{verdict['risk_level']}`\n"
            f"- 需要深度审查概率：`{verdict['needs_deep_review']:.2f}`\n\n"
            f"本次已跳过消耗 Token 的全量模型审查。如需强制进行代码审查，请在本 PR 下评论 `/review`。"
        )
        try:
            http_request(
                f"{gh_api}/repos/{repo}/issues/{pr_number}/comments",
                gh_token,
                body={"body": comment},
                timeout=15,
            )
        except Exception as exc:
            print(f"::warning::Failed to post Jev skip comment: {type(exc).__name__}")
        print("::notice::Jev triage skipped full review for low-risk docs/lockfile PR.")
    else:
        extra = build_extra_instructions(load_base_instructions(repo_root), verdict)
        if extra:
            write_kv_file(
                os.environ.get("GITHUB_ENV"),
                {"DYNACONF_PR_REVIEWER__EXTRA_INSTRUCTIONS": extra},
            )
        print(
            f"::notice::Jev triage completed: risk={verdict['risk_level']} "
            f"change_type={verdict['change_type']} focus={verdict['focus_area']}; running PR-Agent review."
        )

    return 0


if __name__ == "__main__":
    sys.exit(main())
