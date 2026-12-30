#!/usr/bin/env python3
"""Pre-review triage and review-policy router for PR-Agent using Jev System One.

Pipeline: Jev (jev-1.13-free, POST <base>/systemone) returns typed answers only
(choice / noul), never free-form text. Deterministic Python policy combines
those answers with hard path guardrails for Tele-Drive, then chooses:

  - skip:    docs/lockfile-only PRs confirmed low-risk on automatic PR events
  - standard: normal DeepSeek review with Jev focus hints
  - deep:    high-risk/domain-critical PR with detailed project checklists

Design guarantees:
- Manual triggers (issue_comment commands, workflow_dispatch) are NEVER skipped.
- Critical paths (sync, security/crypto, IPC contract, persistence/migrations,
  concurrency/locking, Telegram/network, release/CI/installer, WinFsp mount)
  force the deep tier regardless of Jev output.
- Any Jev/network/schema failure fails OPEN (skip_review=false, tier=standard)
  so the normal PR-Agent review still runs and is never blocked.
- API keys are read from environment variables only and are never logged.
"""

from __future__ import annotations

import fnmatch
import json
import os
import re
import sys
import urllib.error
import urllib.request
from typing import Any

DEFAULT_MODEL = "jev-1.13-free"
DEFAULT_SCHEMA_VERSION = 18
MAX_DIFF_CHARS = 36000
MAX_FILE_PATCH_CHARS = 6000
MAX_STATE_FILES = 200
MAX_PATCH_FILES = 60

# Files that are safe to skip when Jev also confirms low-risk docs/lockfile.
SAFE_DOC_PATTERNS = (
    "README.md",
    "CHANGELOG.md",
    "CONTRIBUTING.md",
    "LICENSE",
    "SECURITY.md",
    "docs/**",
    ".github/PULL_REQUEST_TEMPLATE.md",
    ".github/ISSUE_TEMPLATE/**",
    ".github/CODEOWNERS",
)
SAFE_LOCK_PATTERNS = (
    "Cargo.lock",
    "package-lock.json",
    "docs/THIRD-PARTY-NOTICES.md",
)

# Domain path rules (fnmatch on repo-relative POSIX paths).
PATH_RULES: dict[str, tuple[str, ...]] = {
    "sync_data": (
        "crates/core/src/sync.rs",
        "crates/core/src/merge.rs",
        "crates/core/src/trash.rs",
        "crates/core/src/staging.rs",
        "crates/core/src/m4.rs",
        "crates/core/src/backup.rs",
        "crates/core/src/migration.rs",
        "crates/core/src/remote_index.rs",
        "crates/cli/src/sync.rs",
        "crates/cli/src/recovery.rs",
        "crates/cli/src/migration.rs",
    ),
    "security_credentials": (
        "crates/core/src/crypto.rs",
        "crates/core/src/local_crypto.rs",
        "crates/core/src/staging_crypto.rs",
        "crates/cli/src/crypto.rs",
        "crates/cli/src/encryption.rs",
        "crates/cli/src/tdlib.rs",
        "crates/cli/src/network.rs",
        "crates/cli/src/telegram/**",
        "crates/cli/src/release.rs",
        "crates/cli/src/desktop.rs",
    ),
    "ipc_contract": (
        "src-tauri/src/lib.rs",
        "src-tauri/src/main.rs",
        "scripts/check-ipc-args.py",
    ),
    "persistence": (
        "crates/core/src/lib.rs",
        "crates/core/src/schema.sql",
        "crates/core/src/model.rs",
        "crates/core/src/directories.rs",
        "crates/core/src/imports.rs",
        "crates/core/src/timestamps.rs",
        "crates/core/src/catalogue.rs",
        "crates/core/src/sync.rs",
        "crates/core/src/m4.rs",
        "crates/core/src/trash.rs",
        "crates/core/src/staging.rs",
        "crates/core/src/migration.rs",
    ),
    "concurrency": (
        "crates/core/src/lib.rs",
        "crates/core/src/m4.rs",
        "src-tauri/src/lib.rs",
        "crates/cli/src/desktop.rs",
    ),
    "telegram_network": (
        "crates/cli/src/telegram.rs",
        "crates/cli/src/telegram/**",
        "crates/cli/src/tdlib.rs",
        "crates/cli/src/network.rs",
        "crates/cli/src/desktop.rs",
    ),
    "release_ci": (
        ".github/workflows/**",
        "scripts/package-release.ps1",
        "scripts/code-sign.ps1",
        "scripts/self-signed-cert.ps1",
        "scripts/setup-native.ps1",
        "scripts/generate-third-party-notices.py",
        "scripts/measure-storage.ps1",
        "src-tauri/nsis/**",
        "src-tauri/tauri.conf.json",
        "crates/cli/src/release.rs",
    ),
    "winfsp_mount": ("crates/cli/src/mount.rs",),
    "ui_i18n": ("src/**",),
    "build_config": (
        "Cargo.toml",
        "src-tauri/Cargo.toml",
        "package.json",
        "scripts/build*",
    ),
}

# These domains always require the deep review tier (deterministic hard gate).
FORCE_DEEP_FLAGS = frozenset(
    {
        "sync_data",
        "security_credentials",
        "ipc_contract",
        "persistence",
        "concurrency",
        "telegram_network",
        "release_ci",
        "winfsp_mount",
    }
)

PROJECT_CONTEXT_TEMPLATE = """Tele-Drive is a Windows Telegram supergroup cloud-drive desktop app:
- Rust workspace: crates/core (SQLite catalog, Engine with exclusive repository.lock, sync, staging, trash, recovery, backups, migrations, crypto) and crates/cli (TDLib/Telegram adapter, multipart upload/download, account migration, recovery, release manifest & update install, desktop service entry points).
- Tauri 2 shell: src-tauri/src/lib.rs exposes #[tauri::command]; src/main.ts invoke() uses camelCase argument keys (checked by scripts/check-ipc-args.py); UI strings in src/i18n.ts need matching zh + en keys.
- Distribution: Windows Beta packages are intentionally UNSIGNED (NotSigned Authenticode). Do NOT request code-signing certificates, SmartScreen bypasses, or SignPath. Release integrity relies on Ed25519 signed manifests.
- Data safety: two-way sync/backup/mirror must never silently overwrite diverged content; conflict choices keep_local/keep_remote/keep_both preserve local bytes in sync trash and clear stored resolutions only after success; deletions require explicit confirmation and bulk-delete gating; mounted WinFsp drive writes are local staging and pause uploads/sync/maintenance while mounted.
- Persistence: SQLite migrations use PRAGMA user_version with a strict allowlist in crates/core/src/lib.rs (currently schema v{schema_version}).
- Network: TDLib rate limits/backoff, resumable multipart/range transfers verified by SHA-256; release/update URLs require HTTPS.
"""

QUESTIONS: dict[str, dict[str, Any]] = {
    "change_type": {
        "type": "choice",
        "instructions": "Classify the dominant kind of changes in this pull request from changed file paths and diff.",
        "criteria": {
            "docs_only": "Only Markdown docs, README, CHANGELOG, comments, plain text, or non-code documentation assets changed.",
            "deps_lock_only": "Only dependency lockfiles (Cargo.lock, package-lock.json) or generated third-party notices changed.",
            "tests_only": "Only automated tests or test fixtures changed; no production code or config.",
            "ui_frontend": "Only TypeScript UI/CSS/i18n presentation changed without Tauri IPC command contract changes.",
            "core_logic": "Rust application logic outside sync/storage/security/release-critical modules changed.",
            "sync_storage": "Sync, merge, conflict resolution, delete/overwrite, trash, staging, backup, recovery, or account migration data paths changed.",
            "ipc_contract": "Tauri #[tauri::command] definitions, src/main.ts invoke() arguments/names, or scripts/check-ipc-args.py changed.",
            "security_crypto": "Credentials, tokens, encryption/crypto, TDLib sessions, key derivation, release signing, or untrusted input validation changed.",
            "telegram_network": "TDLib/Telegram messaging, multipart upload/download, range requests, retries/backoff, or network layer changed.",
            "release_ci": "GitHub Actions workflows, release signing/manifest/update verification, packaging scripts, NSIS installer, or Tauri config changed.",
            "build_config": "Cargo.toml, package.json, build scripts, or dependency declarations (without lockfile-only changes) changed.",
        },
    },
    "risk_level": {
        "type": "choice",
        "instructions": "Assess the regression, data-loss, security, or distribution risk of merging this pull request.",
        "criteria": {
            "low": "Docs, comments, formatting, lockfiles, or isolated tests only; no runtime or data-path behavior change.",
            "medium": "Frontend UI presentation, ordinary non-critical logic, or routine refactors with limited blast radius.",
            "high": "Touches file deletion/overwriting, sync conflicts/trash/restore/migration bundles, credentials/encryption, SQLite schema migrations, repository lock/concurrency, Tauri IPC contract, release manifest/updates, GitHub Actions workflows, or NSIS installer.",
        },
    },
    "focus_area": {
        "type": "choice",
        "instructions": "Which single review focus area is most important for a reviewer to examine closely in this pull request?",
        "criteria": {
            "sync_safety": "Sync conflict choices, overwrite/delete safety, trash preservation, recovery/restore, migration bundles.",
            "security_credentials": "Secrets/tokens/credentials/encryption/signing-key safety, path traversal, untrusted input, HTTPS/update URLs.",
            "ipc_ui": "Tauri IPC camelCase arguments, TypeScript types, i18n zh/en keys, UI state and rendering safety.",
            "persistence_migrations": "SQLite PRAGMA user_version migrations, schema.sql, allowlist, fresh/upgrade compatibility.",
            "concurrency_locking": "Exclusive repository.lock, blocking work across await/UI/network, schedulers, cancellation, races.",
            "telegram_network": "TDLib sessions, rate limits/backoff, resumable multipart/range uploads/downloads, SHA-256 verification, retries.",
            "release_packaging": "GitHub Actions permissions/triggers, NSIS installer/uninstaller, Ed25519 release manifest, unsigned Beta policy.",
            "tests_quality": "Test coverage for changed behavior, edge cases, error/interruption paths, UI/IPC tests.",
            "general": "General correctness, error propagation, boundary conditions, cleanup on failure.",
        },
    },
    "needs_deep_review": {
        "type": "noul",
        "instructions": "This change contains non-trivial logic, behavioral, data-safety, or security risks that warrant a full line-by-line code review.",
    },
    "may_lose_or_overwrite_data": {
        "type": "noul",
        "instructions": "This change may lose, overwrite, or corrupt user data (deletion, overwrite, sync conflicts, trash/restore, recovery, migration bundles, destructive schema changes).",
    },
    "may_expose_or_weaken_secrets": {
        "type": "noul",
        "instructions": "This change may expose or weaken secrets, credentials, tokens, encryption, signing keys, session protection, or authentication.",
    },
    "changes_schema_or_ipc": {
        "type": "noul",
        "instructions": "This change modifies persistent SQLite schema/migrations (PRAGMA user_version) or the Tauri IPC command/argument contract.",
    },
    "changes_release_or_ci": {
        "type": "noul",
        "instructions": "This change modifies GitHub Actions workflows, release signing/manifest/update verification, packaging scripts, NSIS installer, or distribution policy.",
    },
    "needs_tests": {
        "type": "noul",
        "instructions": "This change adds or alters behavior that requires new or updated automated tests to verify correctness and regressions.",
    },
}

GUARDRAIL_KEYS = (
    "may_lose_or_overwrite_data",
    "may_expose_or_weaken_secrets",
    "changes_schema_or_ipc",
    "changes_release_or_ci",
    "needs_tests",
)

# Focus guidance (for .pr_agent.toml extra_instructions tail).
FOCUS_GUIDANCE = {
    "sync_safety": (
        "Pay special attention to sync conflict choices (keep_local / keep_remote / keep_both), "
        "local file preservation in sync trash before overwrite/delete, explicit deletion confirmation and bulk-deletion gating, "
        "and verify-first/resumable recovery, restore and migration bundle behavior."
    ),
    "security_credentials": (
        "Pay special attention to hardcoded or logged secrets (api_id/api_hash/phone/code/password/session/passphrase/private keys/API tokens), "
        "encryption/key-derivation integrity, path traversal/symlink/archive validation, and HTTPS enforcement for update/release URLs."
    ),
    "ipc_ui": (
        "Pay special attention to Tauri 2 bare #[tauri::command] camelCase invoke() argument keys in src/main.ts "
        "(snake_case keys are runtime bugs; scripts/check-ipc-args.py must pass), missing zh/en keys in src/i18n.ts, "
        "unsafe innerHTML with untrusted filenames/metadata, and Windows Classic UI structure collisions."
    ),
    "persistence_migrations": (
        "Pay special attention to SQLite PRAGMA user_version migrations and the version allowlist in crates/core/src/lib.rs: "
        "migrations must be idempotent, transactional, safe from every supported prior version, and covered by fresh + upgrade tests."
    ),
    "concurrency_locking": (
        "Pay special attention to Engine::open holding exclusive repository.lock: flag long-running loops/network/UI work holding Engine or std locks across sleeps/awaits, "
        "and check schedulers/watchers honor cancellation, backoff, and lock release."
    ),
    "telegram_network": (
        "Pay special attention to TDLib session protection, rate-limit/backoff handling, resumable multipart/range offsets and final SHA-256 verification, "
        "temp file cleanup on failure/cancel, and actionable error propagation."
    ),
    "release_packaging": (
        "Pay special attention to GitHub Actions trigger/permission/secret safety, fork PR gates, Ed25519 release manifest + artifact size/hash verification, HTTPS update sources, "
        "Windows NSIS installer/uninstaller behavior, and the explicit unsigned Windows Beta policy (never request code signing, SmartScreen bypass, or SignPath)."
    ),
    "tests_quality": (
        "Pay special attention to missing or weakened tests for changed behavior, especially conflict/deletion/migration/IPC/network error and interruption paths."
    ),
    "general": "Pay special attention to edge cases, error propagation, cleanup on failure, off-by-one conditions, and missing tests.",
}

SYNC_CHECKLIST = """Sync / data-loss checklist:
- Verify two-way sync never silently overwrites diverged content. keep_remote must preserve local bytes in sync trash first; keep_both must retain both versions; stored conflict resolutions must be cleared only after the operation succeeds.
- Verify deletions require explicit confirmation and bulk-deletion gating (force_mass_delete / confirmation tokens are never bypassed, defaulted true, or auto-confirmed).
- Verify backup/mirror delete behavior matches its safety gate; snapshot/recovery/restore/migration bundle flows verify integrity and source/target identity first, are resumable, and never partially overwrite existing data.
- Verify file writes are atomic (temp file + fsync/rename where applicable), interrupted runs can resume/reconcile, and tests cover conflict, trash, restore, and interruption paths."""

SECURITY_CHECKLIST = """Security / credentials / encryption checklist:
- No hardcoded, committed, rendered, or logged secrets: Telegram api_id/api_hash/phone/code/2FA/passphrase, TDLib session DB material, local/staging encryption keys, release signing private keys, API tokens.
- Encryption paths (local_crypto, staging_crypto, crypto, encrypted recovery/migration bundles) preserve key derivation/AAD/authentication, reject tampered/truncated inputs, and never silently disable encryption.
- Validate untrusted paths/names/archives against path traversal, symlinks/reparse points, unexpected absolute paths, and archive bombs; validate update/release URLs require HTTPS.
- Ensure errors and diagnostics do not echo credentials or private key material; check TDLib session protection and in-memory credential handling."""

IPC_UI_CHECKLIST = """IPC / UI / i18n checklist:
- Tauri 2 bare #[tauri::command] arguments use camelCase keys in src/main.ts invoke() object literals; snake_case keys are high-severity runtime bugs. scripts/check-ipc-args.py must pass; new commands, renamed/optional args, or dynamic/spread invoke() calls need UI tests or script coverage.
- Every user-facing string must exist in both zh and en records in src/i18n.ts with matching keys and placeholder interpolation.
- Avoid unsafe innerHTML/insertAdjacentHTML with untrusted filenames or metadata; preserve Windows Classic design tokens and avoid <tbody>/.file-name collisions in non-files main panels."""

PERSISTENCE_CHECKLIST = """Persistence / migrations checklist (current schema v{schema_version}):
- Any SQLite schema change needs a versioned, idempotent migration and an updated allowlist match arm in crates/core/src/lib.rs (current max allowed user_version is v{schema_version}). A new version must be accepted and migrated from every previously supported version.
- Keep migrate_* call ordering in Engine::open correct and transactional; migrations must be safe on re-run and not lose existing rows, blobs, sync state, or conflict resolutions.
- Keep schema.sql/model queries consistent; add tests for a fresh database and upgrade from an older schema version."""

CONCURRENCY_CHECKLIST = """Concurrency / locking checklist:
- Engine::open holds an exclusive repository.lock (try_lock -> Error::Busy). Flag any long-running loop, sleep, await, network or UI call that keeps Engine (and the repository lock) held.
- Verify background schedulers/watchers (sync scheduler, snapshot watches, migration jobs) honor cancellation/stop flags, backoff, and release locks promptly; avoid blocking the Tauri UI thread or holding std::sync locks across await.
- Check idempotency/race conditions in resumable flows and error paths that could leave partial state or locks behind."""

TELEGRAM_CHECKLIST = """Telegram / network checklist:
- Respect Telegram/TDLib rate limits and retry-after with backoff; never leak credentials in errors/logs.
- Multipart uploads/downloads and range requests must validate chunk offsets, expected lengths, and final SHA-256; handle interruptions with resumable/reconciliation logic and temp-file cleanup on cancel/failure.
- Validate server-provided metadata/message IDs and surface actionable errors rather than reporting partial success."""

RELEASE_CHECKLIST = """Release / CI / packaging checklist:
- Distribution policy: Windows Beta packages remain UNSIGNED (Authenticode NotSigned). Do NOT request or restore code-signing certificates, SmartScreen bypasses, SignPath, or timestamp services. Flag any secret, private key, or passphrase written to disk or logs.
- Release manifest/update: require Ed25519 signature verification plus artifact size/SHA-256 checks before download/launch; update sources require HTTPS; never trust unverified manifest fields; verify Restart Manager/NSIS installer/uninstaller behavior.
- GitHub Actions: minimal permissions, no secrets in fork PR/untrusted contexts, no PR-controlled expression injection into run blocks, keep comment-command permission checks and workflow_dispatch guards intact; fail-open/fail-closed behavior must be intentional.
- Keep Cargo.toml / package.json / src-tauri/tauri.conf.json / NSIS template / release manifests consistent; CI gates (cargo fmt/test/clippy, check-ipc-args.py, third-party notices, npm build + UI tests) must stay green."""

WINFSP_CHECKLIST = """WinFsp mounted-drive checklist:
- Mounted-drive writes are local staging only: uploads, sync, and maintenance must pause while mounted; unmount is required before uploading staged files.
- Verify mount/unmount error handling and that mount state never bypasses repository lock/state checks."""

TESTS_CHECKLIST = """Tests checklist:
- New or changed behavior needs Rust tests, including error/interruption/conflict/migration paths where relevant; UI/IPC changes need Playwright/TS tests.
- Check existing tests were not weakened, deleted, or replaced with trivial assertions. Flag risky logic changes with no test coverage."""

GENERAL_CHECKLIST = """General correctness checklist:
- Check error propagation, boundary conditions, cleanup on failure, and consistency with existing patterns in crates/core, crates/cli, src-tauri, and src. Only report concrete, verifiable issues."""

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


def detect_schema_version(repo_root: str) -> int:
    """Read the highest schema allowlist version from crates/core/src/lib.rs."""
    path = os.path.join(repo_root, "crates", "core", "src", "lib.rs")
    try:
        with open(path, "r", encoding="utf-8") as fh:
            text = fh.read()
        match = re.search(r"match\s+version\s*\{(.*?)\n\s*_\s*=>", text, re.S)
        if match:
            arms = [int(v) for v in re.findall(r"^\s*(\d+)\s*=>", match.group(1), re.M)]
            if arms:
                return max(arms)
    except Exception:
        pass
    return DEFAULT_SCHEMA_VERSION


def fetch_pr_context(
    repo: str, pr_number: str, token: str, api_base: str
) -> tuple[str, str, list[dict[str, str]]]:
    """Return (title, jev_state_text, files_info). files_info entries: {filename, status, patch}."""
    meta = http_request(f"{api_base.rstrip('/')}/repos/{repo}/pulls/{pr_number}", token)
    title = str(meta.get("title", ""))
    body = str(meta.get("body") or "")[:4000]

    files_summary: list[str] = []
    files_info: list[dict[str, str]] = []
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
            patch = str(f.get("patch") or "")
            files_summary.append(f"{fname} ({status}, +{add}/-{rem})")
            files_info.append({"filename": fname, "status": status, "patch": patch})
            if patch and diff_budget > 0 and len(files_summary) <= MAX_STATE_FILES and len(diff_parts) < MAX_PATCH_FILES:
                per_file = patch[:MAX_FILE_PATCH_CHARS]
                chunk = f"--- {fname} ---\n{per_file}\n"
                if len(chunk) > diff_budget:
                    chunk = chunk[:diff_budget] + "\n...[diff truncated]...\n"
                diff_parts.append(chunk)
                diff_budget -= len(chunk)
        if len(files) < 100:
            break

    schema_version = detect_schema_version(os.environ.get("GITHUB_WORKSPACE") or os.getcwd())
    context = PROJECT_CONTEXT_TEMPLATE.format(schema_version=schema_version)
    state_text = (
        context
        + "\nEvaluate this pull request for review tiering and risk triage.\n\n"
        + f"PR title: {title}\nPR description: {body}\n\n"
        + f"Changed files ({len(files_summary)} listed):\n"
        + "\n".join(files_summary[:MAX_STATE_FILES])
        + "\n\nUnified diff excerpts:\n"
        + "\n".join(diff_parts)
    )
    return title, state_text, files_info


def _matches_any(path: str, patterns: tuple[str, ...]) -> bool:
    return any(fnmatch.fnmatchcase(path, pat) for pat in patterns)


def analyze_files(files_info: list[dict[str, str]]) -> dict[str, Any]:
    """Deterministically map changed files/diff lines to project risk flags and safety."""
    flags: set[str] = set()
    all_safe = bool(files_info)

    for info in files_info:
        path = str(info.get("filename", "")).replace("\\", "/")
        if not (_matches_any(path, SAFE_DOC_PATTERNS) or _matches_any(path, SAFE_LOCK_PATTERNS)):
            all_safe = False
        for flag, patterns in PATH_RULES.items():
            if _matches_any(path, patterns):
                flags.add(flag)

        patch = str(info.get("patch") or "")
        if path == "src/main.ts" and re.search(r"(?m)^[+-].*\binvoke\s*\(", patch):
            flags.add("ipc_contract")
        if re.search(r"(?m)^[+-].*#\[tauri::command", patch):
            flags.add("ipc_contract")
        if re.search(r"(?m)^[+-].*(PRAGMA\s+user_version|user_version\s*=|CREATE\s+TABLE|ALTER\s+TABLE)", patch, re.I):
            if path.startswith("crates/core/src/"):
                flags.add("persistence")

    return {"flags": sorted(flags), "all_safe": all_safe}


def parse_verdict(response: dict[str, Any]) -> dict[str, Any]:
    answers = response.get("answers")
    if not isinstance(answers, dict):
        raise ValueError("Jev response missing 'answers' object")

    change = answers.get("change_type") or {}
    risk = answers.get("risk_level") or {}
    focus = answers.get("focus_area") or {}
    need = answers.get("needs_deep_review") or {}

    change_type = change.get("choice")
    risk_level = risk.get("choice")
    focus_area = focus.get("choice")
    needs_review = need.get("noul")

    if change_type not in VALID_CHANGE_TYPES or risk_level not in VALID_RISK_LEVELS:
        raise ValueError(f"Unexpected Jev choice values: change={change_type!r} risk={risk_level!r}")
    if not isinstance(needs_review, (int, float)) or not (0.0 <= float(needs_review) <= 1.0):
        raise ValueError(f"Unexpected Jev noul value: {needs_review!r}")
    if focus_area not in VALID_FOCUS_AREAS:
        focus_area = "general"

    guardrails: dict[str, float] = {}
    for key in GUARDRAIL_KEYS:
        item = answers.get(key) or {}
        value = item.get("noul") if isinstance(item, dict) else None
        if not isinstance(value, (int, float)) or not (0.0 <= float(value) <= 1.0):
            raise ValueError(f"Unexpected Jev guardrail {key!r}: {value!r}")
        guardrails[key] = float(value)

    return {
        "change_type": change_type,
        "change_confidence": float(change.get("confidence", 0.0)),
        "risk_level": risk_level,
        "risk_confidence": float(risk.get("confidence", 0.0)),
        "needs_deep_review": float(needs_review),
        "focus_area": focus_area,
        "guardrails": guardrails,
    }


def decide_review(
    verdict: dict[str, Any],
    analysis: dict[str, Any],
    allow_skip: bool,
) -> dict[str, Any]:
    """Deterministic tier decision: skip / standard / deep."""
    flags = set(analysis["flags"])
    guard = verdict["guardrails"]

    deep_reasons: list[str] = []
    for flag in sorted(flags & FORCE_DEEP_FLAGS):
        deep_reasons.append(f"critical path flag: {flag}")
    if verdict["risk_level"] == "high":
        deep_reasons.append("Jev risk_level=high")
    if verdict["change_type"] in ("sync_storage", "ipc_contract", "security_crypto", "release_ci"):
        deep_reasons.append(f"Jev change_type={verdict['change_type']}")
    for key in ("may_lose_or_overwrite_data", "may_expose_or_weaken_secrets", "changes_schema_or_ipc", "changes_release_or_ci"):
        if guard[key] >= 0.5:
            deep_reasons.append(f"Jev {key}={guard[key]:.2f}")

    skip = (
        allow_skip
        and bool(analysis["all_safe"])
        and verdict["change_type"] in ("docs_only", "deps_lock_only")
        and verdict["risk_level"] == "low"
        and verdict["needs_deep_review"] < 0.35
        and max(
            guard["may_lose_or_overwrite_data"],
            guard["may_expose_or_weaken_secrets"],
            guard["changes_schema_or_ipc"],
            guard["changes_release_or_ci"],
        )
        < 0.25
    )

    if skip:
        tier = "skip"
    elif deep_reasons:
        tier = "deep"
    else:
        tier = "standard"

    return {
        "tier": tier,
        "skip": skip,
        "flags": sorted(flags),
        "deep_reasons": deep_reasons,
    }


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


def _checklist_for_flags(flags: set[str], guard: dict[str, float], focus: str, schema_version: int) -> list[str]:
    ordered: list[str] = []
    if (
        "sync_data" in flags
        or guard.get("may_lose_or_overwrite_data", 0.0) >= 0.5
        or focus == "sync_safety"
    ):
        ordered.append(SYNC_CHECKLIST)
    if (
        "security_credentials" in flags
        or guard.get("may_expose_or_weaken_secrets", 0.0) >= 0.5
        or focus == "security_credentials"
    ):
        ordered.append(SECURITY_CHECKLIST)
    if (
        "ipc_contract" in flags
        or focus == "ipc_ui"
        or (guard.get("changes_schema_or_ipc", 0.0) >= 0.5 and "persistence" not in flags)
    ):
        ordered.append(IPC_UI_CHECKLIST)
    if (
        "persistence" in flags
        or focus == "persistence_migrations"
        or guard.get("changes_schema_or_ipc", 0.0) >= 0.5
    ):
        ordered.append(PERSISTENCE_CHECKLIST.format(schema_version=schema_version))
    if "concurrency" in flags or focus == "concurrency_locking":
        ordered.append(CONCURRENCY_CHECKLIST)
    if "telegram_network" in flags or focus == "telegram_network":
        ordered.append(TELEGRAM_CHECKLIST)
    if (
        "release_ci" in flags
        or focus == "release_packaging"
        or guard.get("changes_release_or_ci", 0.0) >= 0.5
    ):
        ordered.append(RELEASE_CHECKLIST)
    if "winfsp_mount" in flags:
        ordered.append(WINFSP_CHECKLIST)
    if focus == "tests_quality" or guard.get("needs_tests", 0.0) >= 0.5:
        ordered.append(TESTS_CHECKLIST)
    if not ordered or focus == "general":
        ordered.append(GENERAL_CHECKLIST)
    return ordered


def build_extra_instructions(
    base: str | None,
    verdict: dict[str, Any],
    decision: dict[str, Any],
    schema_version: int,
) -> str | None:
    if not base:
        # Never write an override that would wipe out repository policy in .pr_agent.toml.
        return None

    guard = verdict["guardrails"]
    lines = [
        "",
        "",
        "Jev pre-review triage (advisory hints from the jev-1.13-free judge model; "
        "apply these in addition to all rules above, and still report any genuine bugs you find):",
        f"- Review tier: {decision['tier']}"
        + (f" ({'; '.join(decision['deep_reasons'])})" if decision["deep_reasons"] else ""),
        f"- Classified change type: {verdict['change_type']} (confidence {verdict['change_confidence']:.2f})",
        f"- Pre-assessed regression risk: {verdict['risk_level']} (confidence {verdict['risk_confidence']:.2f})",
        f"- Recommended primary focus: {verdict['focus_area']} (P(deep review)={verdict['needs_deep_review']:.2f})",
        f"- Detected path flags: {', '.join(decision['flags']) if decision['flags'] else 'none'}",
        "- Guardrail probabilities: "
        + ", ".join(f"{k}={guard[k]:.2f}" for k in GUARDRAIL_KEYS),
        f"- Focus guidance: {FOCUS_GUIDANCE[verdict['focus_area']]}",
    ]

    if decision["tier"] == "deep":
        lines.append("")
        lines.append(
            "Deep review mode is enabled. Be exhaustive and concrete: verify the applicable Tele-Drive "
            "invariants below against the exact diff and surrounding code, report real defects with file/line "
            "references and minimal fixes, and avoid speculative noise. "
            "Distribution policy reminder: Windows Beta packages are intentionally unsigned; never request "
            "code signing, Authenticode certificates, SmartScreen bypass, or SignPath restoration."
        )
        checklists = _checklist_for_flags(set(decision["flags"]), guard, verdict["focus_area"], schema_version)
        for checklist in checklists:
            lines.append("")
            lines.append(checklist)
    else:
        lines.append("")
        lines.append("Standard review mode. Apply the project policy rules above plus the focus guidance and checklist below.")
        focus_checklist = _checklist_for_flags(set(), guard, verdict["focus_area"], schema_version)
        for checklist in focus_checklist[:1]:
            lines.append("")
            lines.append(checklist)

    return base.rstrip() + "\n".join(lines) + "\n"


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


def github_comment_exists(repo: str, pr_number: str, token: str, gh_api: str, marker: str) -> bool:
    try:
        comments = http_request(
            f"{gh_api}/repos/{repo}/issues/{pr_number}/comments?per_page=100",
            token,
            timeout=15,
        )
        return isinstance(comments, list) and any(marker in str(c.get("body", "")) for c in comments)
    except Exception:
        return False


def post_comment_once(
    repo: str,
    pr_number: str,
    token: str,
    gh_api: str,
    marker: str,
    body: str,
) -> None:
    if github_comment_exists(repo, pr_number, token, gh_api, marker):
        return
    try:
        http_request(
            f"{gh_api}/repos/{repo}/issues/{pr_number}/comments",
            token,
            body={"body": body},
            timeout=15,
        )
    except Exception as exc:
        print(f"::warning::Failed to post Jev triage comment: {type(exc).__name__}")


def set_fallback_outputs(reason: str) -> None:
    write_kv_file(
        os.environ.get("GITHUB_OUTPUT"),
        {
            "skip_review": "false",
            "triage_ran": "false",
            "review_tier": "standard",
            "focus_area": "general",
            "risk_level": "unknown",
            "change_type": "unknown",
        },
    )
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
    schema_version = detect_schema_version(repo_root)

    if not enabled or not api_key or not jev_base or not pr_number or not repo:
        set_fallback_outputs("triage disabled or missing config")
        return 0

    # Only automatic PR events may skip review; manual/virtual events still get advisory triage.
    allow_skip = event_name == "pull_request"

    try:
        title, state_text, files_info = fetch_pr_context(repo, pr_number, gh_token, gh_api)
        jev_resp = http_request(
            f"{jev_base}/systemone",
            api_key,
            body={"model": model, "state": {"pull_request": state_text}, "questions": QUESTIONS},
            timeout=timeout,
        )
        verdict = parse_verdict(jev_resp)
    except Exception as exc:
        # Fail-open: never block PR review because the triage model failed.
        set_fallback_outputs(f"Jev call/parse failed: {type(exc).__name__}: {str(exc)[:160]}")
        return 0

    analysis = analyze_files(files_info)
    decision = decide_review(verdict, analysis, allow_skip=allow_skip)
    usage = jev_resp.get("usage") or {}
    guard = verdict["guardrails"]

    summary_md = (
        "### Jev 前置分诊（`" + model + "`）\n\n"
        f"- PR: {title}\n"
        f"- 审查层级 `review_tier`: **`{decision['tier']}`**"
        + (f"（{'；'.join(decision['deep_reasons'])}）" if decision["deep_reasons"] else "")
        + "\n"
        f"- 变更类型 `change_type`: **`{verdict['change_type']}`** (confidence {verdict['change_confidence']:.2f})\n"
        f"- 风险等级 `risk_level`: **`{verdict['risk_level']}`** (confidence {verdict['risk_confidence']:.2f})\n"
        f"- 建议重点 `focus_area`: **`{verdict['focus_area']}`**\n"
        f"- 路径标记 `flags`: `{', '.join(decision['flags']) if decision['flags'] else 'none'}`\n"
        f"- 护栏概率: data_loss={guard['may_lose_or_overwrite_data']:.2f}, "
        f"secrets={guard['may_expose_or_weaken_secrets']:.2f}, "
        f"schema_or_ipc={guard['changes_schema_or_ipc']:.2f}, "
        f"release_or_ci={guard['changes_release_or_ci']:.2f}, "
        f"needs_tests={guard['needs_tests']:.2f}, deep_review={verdict['needs_deep_review']:.2f}\n"
        f"- 检测到的 schema 版本: v{schema_version}\n"
        f"- Jev Token 用量: input={usage.get('input_tokens', '?')}, output={usage.get('output_tokens', '?')}\n"
    )
    summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary_path:
        with open(summary_path, "a", encoding="utf-8") as fh:
            fh.write(summary_md + "\n")

    write_kv_file(
        os.environ.get("GITHUB_OUTPUT"),
        {
            "skip_review": "true" if decision["skip"] else "false",
            "triage_ran": "true",
            "review_tier": decision["tier"],
            "focus_area": verdict["focus_area"],
            "risk_level": verdict["risk_level"],
            "change_type": verdict["change_type"],
        },
    )

    if decision["skip"]:
        comment = (
            "<!-- jev-triage-skip -->\n"
            "🧠 **Jev 前置分诊结果（`" + model + "`）**：判定为低风险纯文档 / 锁文件变更。\n"
            f"- 变更类型：`{verdict['change_type']}`（置信度 {verdict['change_confidence']:.2f}）\n"
            f"- 风险等级：`{verdict['risk_level']}`\n"
            f"- 需要深度审查概率：`{verdict['needs_deep_review']:.2f}`\n\n"
            "本次已跳过消耗 Token 的全量模型审查。如需强制进行代码审查，请在本 PR 下评论 `/review`。"
        )
        post_comment_once(repo, pr_number, gh_token, gh_api, "<!-- jev-triage-skip -->", comment)
        print("::notice::Jev triage skipped full review for low-risk docs/lockfile PR.")
    elif decision["tier"] == "deep":
        extra = build_extra_instructions(
            load_base_instructions(repo_root), verdict, decision, schema_version
        )
        if extra:
            write_kv_file(
                os.environ.get("GITHUB_ENV"),
                {"DYNACONF_PR_REVIEWER__EXTRA_INSTRUCTIONS": extra},
            )
        comment = (
            "<!-- jev-triage-deep -->\n"
            "🔬 **Jev 前置分诊结果（`" + model + "`）**：判定为 **深度审查（deep）**。\n"
            f"- 变更类型：`{verdict['change_type']}`（置信度 {verdict['change_confidence']:.2f}）\n"
            f"- 风险等级：`{verdict['risk_level']}`（置信度 {verdict['risk_confidence']:.2f}）\n"
            f"- 建议审查重点：`{verdict['focus_area']}`\n"
            f"- 触发原因：{'；'.join(decision['deep_reasons']) if decision['deep_reasons'] else 'risk guardrails'}\n"
            f"- 护栏概率：数据丢失/覆盖 {guard['may_lose_or_overwrite_data']:.2f}，凭据/加密 {guard['may_expose_or_weaken_secrets']:.2f}，"
            f"Schema/IPC {guard['changes_schema_or_ipc']:.2f}，发布/CI {guard['changes_release_or_ci']:.2f}\n\n"
            "后续审查将使用 `deepseek-v4.1-flash-free`（`reasoning_effort=max`）按项目专项检查清单执行。"
        )
        post_comment_once(repo, pr_number, gh_token, gh_api, "<!-- jev-triage-deep -->", comment)
        print(
            f"::notice::Jev triage deep review: risk={verdict['risk_level']} "
            f"change_type={verdict['change_type']} focus={verdict['focus_area']} "
            f"flags={','.join(decision['flags']) or 'none'}; running PR-Agent deep review."
        )
    else:
        extra = build_extra_instructions(
            load_base_instructions(repo_root), verdict, decision, schema_version
        )
        if extra:
            write_kv_file(
                os.environ.get("GITHUB_ENV"),
                {"DYNACONF_PR_REVIEWER__EXTRA_INSTRUCTIONS": extra},
            )
        print(
            f"::notice::Jev triage standard review: risk={verdict['risk_level']} "
            f"change_type={verdict['change_type']} focus={verdict['focus_area']}; running PR-Agent review."
        )

    return 0


if __name__ == "__main__":
    sys.exit(main())
