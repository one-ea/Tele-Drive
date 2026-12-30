#!/usr/bin/env python3
"""Unit tests for scripts/jev_triage.py review routing policy.

Run: python scripts/test_jev_triage.py
"""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import os
import pathlib
import tempfile
import unittest
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("jev_triage", ROOT / "scripts" / "jev_triage.py")
jt = importlib.util.module_from_spec(SPEC)
assert SPEC.loader is not None
SPEC.loader.exec_module(jt)


def make_verdict(
    change_type: str = "docs_only",
    risk: str = "low",
    focus: str = "general",
    needs: float = 0.05,
    guard: float = 0.05,
    guard_overrides: dict[str, float] | None = None,
) -> dict:
    guardrails = {
        "may_lose_or_overwrite_data": guard,
        "may_expose_or_weaken_secrets": guard,
        "changes_schema_or_ipc": guard,
        "changes_release_or_ci": guard,
        "needs_tests": guard,
    }
    if guard_overrides:
        guardrails.update(guard_overrides)
    return {
        "change_type": change_type,
        "change_confidence": 0.99,
        "risk_level": risk,
        "risk_confidence": 0.99,
        "needs_deep_review": needs,
        "focus_area": focus,
        "guardrails": guardrails,
    }


def fake_jev_response(answers: dict) -> dict:
    return {"model": "jev-1.13-free", "answers": answers, "usage": {"input_tokens": 100, "output_tokens": 20}}


def full_answers(
    change: str = "sync_storage",
    risk: str = "high",
    focus: str = "sync_safety",
    needs: float = 0.9,
    guard: float = 0.8,
) -> dict:
    return {
        "change_type": {"choice": change, "confidence": 1.0, "probabilities": {change: 1.0}},
        "risk_level": {"choice": risk, "confidence": 1.0, "probabilities": {risk: 1.0}},
        "focus_area": {"choice": focus, "confidence": 1.0, "probabilities": {focus: 1.0}},
        "needs_deep_review": {"type": "noul", "noul": needs},
        "may_lose_or_overwrite_data": {"type": "noul", "noul": guard},
        "may_expose_or_weaken_secrets": {"type": "noul", "noul": guard},
        "changes_schema_or_ipc": {"type": "noul", "noul": guard},
        "changes_release_or_ci": {"type": "noul", "noul": guard},
        "needs_tests": {"type": "noul", "noul": 0.5},
    }


class PathAndTierTests(unittest.TestCase):
    def test_docs_only_skips_when_confirmed(self) -> None:
        analysis = jt.analyze_files(
            [{"filename": "README.md", "patch": "+typo"}, {"filename": "docs/guide.md", "status": "modified"}]
        )
        self.assertTrue(analysis["all_safe"])
        decision = jt.decide_review(make_verdict(), analysis, allow_skip=True)
        self.assertTrue(decision["skip"])
        self.assertEqual(decision["tier"], "skip")

    def test_lockfile_only_skips(self) -> None:
        analysis = jt.analyze_files([{"filename": "Cargo.lock", "patch": "-version = 1\n+version = 2"}])
        self.assertTrue(analysis["all_safe"])
        decision = jt.decide_review(make_verdict(change_type="deps_lock_only"), analysis, allow_skip=True)
        self.assertEqual(decision["tier"], "skip")

    def test_critical_path_never_skips_and_forces_deep(self) -> None:
        analysis = jt.analyze_files([{"filename": "crates/core/src/sync.rs", "patch": "+fn x() {}"}])
        decision = jt.decide_review(make_verdict(), analysis, allow_skip=True)
        self.assertFalse(decision["skip"])
        self.assertEqual(decision["tier"], "deep")
        self.assertIn("sync_data", decision["flags"])

    def test_workflow_change_forces_deep(self) -> None:
        analysis = jt.analyze_files([{"filename": ".github/workflows/ci.yml", "patch": "+run: echo hi"}])
        decision = jt.decide_review(make_verdict(), analysis, allow_skip=True)
        self.assertEqual(decision["tier"], "deep")
        self.assertIn("release_ci", decision["flags"])

    def test_main_ts_invoke_diff_signal_forces_deep(self) -> None:
        analysis = jt.analyze_files(
            [
                {
                    "filename": "src/main.ts",
                    "patch": '+  await invoke("profile_save", { profile_id: id });',
                }
            ]
        )
        decision = jt.decide_review(make_verdict(change_type="ui_frontend", risk="medium"), analysis, allow_skip=True)
        self.assertEqual(decision["tier"], "deep")
        self.assertIn("ipc_contract", decision["flags"])

    def test_main_ts_plain_ui_is_standard_not_deep(self) -> None:
        analysis = jt.analyze_files([{"filename": "src/main.ts", "patch": "+  el.classList.add('is-open');"}])
        decision = jt.decide_review(
            make_verdict(change_type="ui_frontend", risk="medium", focus="ipc_ui", needs=0.4, guard=0.2),
            analysis,
            allow_skip=True,
        )
        self.assertEqual(decision["tier"], "standard")
        self.assertFalse(decision["skip"])

    def test_manual_event_never_skips(self) -> None:
        analysis = jt.analyze_files([{"filename": "README.md", "patch": "+text"}])
        decision = jt.decide_review(make_verdict(), analysis, allow_skip=False)
        self.assertFalse(decision["skip"])
        self.assertEqual(decision["tier"], "standard")

    def test_high_guardrail_forces_deep_even_for_safe_paths(self) -> None:
        analysis = jt.analyze_files([{"filename": "docs/guide.md", "patch": "+text"}])
        verdict = make_verdict(guard_overrides={"may_lose_or_overwrite_data": 0.8})
        decision = jt.decide_review(verdict, analysis, allow_skip=True)
        self.assertFalse(decision["skip"])
        self.assertEqual(decision["tier"], "deep")

    def test_parse_verdict_rejects_bad_shapes(self) -> None:
        with self.assertRaises(ValueError):
            jt.parse_verdict({})
        answers = full_answers()
        answers["risk_level"]["choice"] = "catastrophic"
        with self.assertRaises(ValueError):
            jt.parse_verdict({"answers": answers})
        answers = full_answers()
        answers["may_lose_or_overwrite_data"]["noul"] = 2.0
        with self.assertRaises(ValueError):
            jt.parse_verdict({"answers": answers})

    def test_detect_schema_version(self) -> None:
        version = jt.detect_schema_version(str(ROOT))
        self.assertIsInstance(version, int)
        self.assertGreaterEqual(version, 18)

    def test_every_focus_area_has_checklist(self) -> None:
        for focus in jt.VALID_FOCUS_AREAS:
            checklists = jt._checklist_for_flags(set(), {}, focus, 18)
            self.assertTrue(checklists, f"no checklist for focus {focus}")

    def test_unsigned_beta_policy_present(self) -> None:
        toml_text = (ROOT / ".pr_agent.toml").read_text(encoding="utf-8")
        self.assertIn("UNSIGNED", toml_text)
        self.assertIn("Do NOT request code-signing certificates", toml_text)
        self.assertIn("Do NOT request or restore code-signing certificates", jt.RELEASE_CHECKLIST)
        self.assertIn("SignPath", jt.RELEASE_CHECKLIST)


class ExtraInstructionTests(unittest.TestCase):
    def test_deep_instructions_preserve_base_and_add_checklists(self) -> None:
        verdict = make_verdict(change_type="sync_storage", risk="high", focus="sync_safety", needs=0.9, guard=0.8)
        analysis = jt.analyze_files(
            [{"filename": "crates/core/src/sync.rs", "patch": "+fn x() {}"}]
        )
        decision = jt.decide_review(verdict, analysis, allow_skip=True)
        out = jt.build_extra_instructions("BASE POLICY TEXT", verdict, decision, schema_version=7)
        self.assertIsNotNone(out)
        assert out is not None
        self.assertTrue(out.startswith("BASE POLICY TEXT"))
        self.assertIn("Deep review mode is enabled", out)
        self.assertIn("Sync / data-loss checklist", out)
        self.assertIn("Persistence / migrations checklist (current schema v7)", out)
        self.assertIn("intentionally unsigned", out)
        self.assertIn("keep_remote", out)

    def test_standard_instructions_use_focus_checklist(self) -> None:
        verdict = make_verdict(change_type="ui_frontend", risk="medium", focus="ipc_ui", needs=0.4, guard=0.2)
        analysis = jt.analyze_files([{"filename": "src/styles.css", "patch": "+.x{}"}])
        decision = jt.decide_review(verdict, analysis, allow_skip=True)
        out = jt.build_extra_instructions("BASE POLICY TEXT", verdict, decision, schema_version=18)
        self.assertIsNotNone(out)
        assert out is not None
        self.assertIn("Standard review mode", out)
        self.assertIn("IPC / UI / i18n checklist", out)

    def test_no_base_returns_none(self) -> None:
        verdict = make_verdict()
        decision = {"tier": "standard", "skip": False, "flags": [], "deep_reasons": []}
        self.assertIsNone(jt.build_extra_instructions(None, verdict, decision, 18))


class MainFlowTests(unittest.TestCase):
    def _env(self, td: str) -> dict[str, str]:
        return {
            "TRIAGE_ENABLED": "true",
            "TRIAGE_EVENT_NAME": "pull_request",
            "JEV_API_KEY": "dummy",
            "JEV_API_BASE": "https://example.test/v1",
            "JEV_MODEL": "jev-1.13-free",
            "GH_TOKEN": "dummy",
            "GITHUB_REPOSITORY": "one-ea/Tele-Drive",
            "PR_NUMBER": "42",
            "GITHUB_API_URL": "https://api.example.test",
            "GITHUB_WORKSPACE": str(ROOT),
            "GITHUB_OUTPUT": os.path.join(td, "out.txt"),
            "GITHUB_ENV": os.path.join(td, "env.txt"),
            "GITHUB_STEP_SUMMARY": os.path.join(td, "summary.md"),
        }

    def test_main_deep_outputs_env_and_comment(self) -> None:
        calls: list[tuple[str, dict | None]] = []

        def fake_http(url: str, token: str, body=None, accept="application/json", timeout=25.0):
            calls.append((url, body))
            if url.endswith("/systemone"):
                return fake_jev_response(full_answers())
            if "/comments" in url and body is None:
                return []
            return {"ok": True}

        with tempfile.TemporaryDirectory() as td:
            env = self._env(td)
            for p in (env["GITHUB_OUTPUT"], env["GITHUB_ENV"], env["GITHUB_STEP_SUMMARY"]):
                pathlib.Path(p).write_text("", encoding="utf-8")
            files = [{"filename": "crates/core/src/sync.rs", "status": "modified", "patch": "+fn x() {}"}]
            with mock.patch.dict(os.environ, env, clear=False), \
                 mock.patch.object(jt, "fetch_pr_context", return_value=("sync change", "state", files)), \
                 mock.patch.object(jt, "http_request", side_effect=fake_http), \
                 contextlib.redirect_stdout(io.StringIO()):
                rc = jt.main()
            self.assertEqual(rc, 0)
            out = pathlib.Path(env["GITHUB_OUTPUT"]).read_text(encoding="utf-8")
            env_txt = pathlib.Path(env["GITHUB_ENV"]).read_text(encoding="utf-8")
            summary = pathlib.Path(env["GITHUB_STEP_SUMMARY"]).read_text(encoding="utf-8")
            self.assertIn("skip_review=false", out)
            self.assertIn("review_tier=deep", out)
            self.assertIn("focus_area=sync_safety", out)
            self.assertIn("DYNACONF_PR_REVIEWER__EXTRA_INSTRUCTIONS", env_txt)
            self.assertIn("Project-specific context", env_txt)
            self.assertIn("Deep review mode is enabled", env_txt)
            self.assertIn("current schema v", env_txt)
            self.assertIn("review_tier", summary)
            # Deep comment posted once via issues comments endpoint
            comment_posts = [b for u, b in calls if "/comments" in u and b and "body" in b]
            self.assertEqual(len(comment_posts), 1)
            self.assertIn("jev-triage-deep", comment_posts[0]["body"])

    def test_main_docs_skip_posts_comment_and_skips(self) -> None:
        calls: list[tuple[str, dict | None]] = []

        def fake_http(url: str, token: str, body=None, accept="application/json", timeout=25.0):
            calls.append((url, body))
            if url.endswith("/systemone"):
                return fake_jev_response(
                    full_answers(change="docs_only", risk="low", focus="general", needs=0.02, guard=0.02)
                )
            if "/comments" in url and body is None:
                return []
            return {"ok": True}

        with tempfile.TemporaryDirectory() as td:
            env = self._env(td)
            for p in (env["GITHUB_OUTPUT"], env["GITHUB_ENV"], env["GITHUB_STEP_SUMMARY"]):
                pathlib.Path(p).write_text("", encoding="utf-8")
            files = [{"filename": "docs/guide.md", "status": "modified", "patch": "+text"}]
            with mock.patch.dict(os.environ, env, clear=False), \
                 mock.patch.object(jt, "fetch_pr_context", return_value=("docs change", "state", files)), \
                 mock.patch.object(jt, "http_request", side_effect=fake_http), \
                 contextlib.redirect_stdout(io.StringIO()):
                rc = jt.main()
            self.assertEqual(rc, 0)
            out = pathlib.Path(env["GITHUB_OUTPUT"]).read_text(encoding="utf-8")
            self.assertIn("skip_review=true", out)
            self.assertIn("review_tier=skip", out)
            self.assertEqual(pathlib.Path(env["GITHUB_ENV"]).read_text(encoding="utf-8"), "")
            comment_posts = [b for u, b in calls if "/comments" in u and b and "body" in b]
            self.assertEqual(len(comment_posts), 1)
            self.assertIn("jev-triage-skip", comment_posts[0]["body"])

    def test_main_manual_event_runs_advisory_without_skip(self) -> None:
        def fake_http(url: str, token: str, body=None, accept="application/json", timeout=25.0):
            if url.endswith("/systemone"):
                return fake_jev_response(
                    full_answers(change="docs_only", risk="low", focus="general", needs=0.02, guard=0.02)
                )
            if "/comments" in url and body is None:
                return []
            return {"ok": True}

        with tempfile.TemporaryDirectory() as td:
            env = self._env(td)
            env["TRIAGE_EVENT_NAME"] = "issue_comment"
            for p in (env["GITHUB_OUTPUT"], env["GITHUB_ENV"], env["GITHUB_STEP_SUMMARY"]):
                pathlib.Path(p).write_text("", encoding="utf-8")
            files = [{"filename": "docs/guide.md", "status": "modified", "patch": "+text"}]
            with mock.patch.dict(os.environ, env, clear=False), \
                 mock.patch.object(jt, "fetch_pr_context", return_value=("docs change", "state", files)), \
                 mock.patch.object(jt, "http_request", side_effect=fake_http), \
                 contextlib.redirect_stdout(io.StringIO()):
                rc = jt.main()
            self.assertEqual(rc, 0)
            out = pathlib.Path(env["GITHUB_OUTPUT"]).read_text(encoding="utf-8")
            self.assertIn("skip_review=false", out)
            self.assertIn("review_tier=standard", out)

    def test_main_fails_open_when_jev_errors(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            env = self._env(td)
            for p in (env["GITHUB_OUTPUT"], env["GITHUB_ENV"], env["GITHUB_STEP_SUMMARY"]):
                pathlib.Path(p).write_text("", encoding="utf-8")
            with mock.patch.dict(os.environ, env, clear=False), \
                 mock.patch.object(jt, "fetch_pr_context", side_effect=RuntimeError("boom")), \
                 contextlib.redirect_stdout(io.StringIO()):
                rc = jt.main()
            self.assertEqual(rc, 0)
            out = pathlib.Path(env["GITHUB_OUTPUT"]).read_text(encoding="utf-8")
            self.assertIn("skip_review=false", out)
            self.assertIn("review_tier=standard", out)
            self.assertIn("triage_ran=false", out)

    def test_comment_dedup(self) -> None:
        posted: list[dict] = []

        def fake_http(url: str, token: str, body=None, accept="application/json", timeout=25.0):
            if body is None:
                return [{"body": "existing <!-- jev-triage-deep --> comment"}]
            posted.append(body)
            return {}

        with mock.patch.object(jt, "http_request", side_effect=fake_http):
            jt.post_comment_once("a/b", "1", "t", "https://api.example.test", "<!-- jev-triage-deep -->", "body")
        self.assertEqual(posted, [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
