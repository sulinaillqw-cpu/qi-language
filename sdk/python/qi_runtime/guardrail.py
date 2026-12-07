"""Reusable fail-closed AI Agent tool-calling guardrail middleware powered by Qi."""

from __future__ import annotations

import json
import threading
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Callable, Dict, Optional, Tuple

from .client import QiInvocationError, QiRuntime


class ToolBlockedError(PermissionError):
    """Raised when a Qi policy cartridge denies or fails-closed on an AI tool call."""

    def __init__(self, decision: Dict[str, Any]):
        self.decision = decision
        rule_id = decision.get("rule_id", "POLICY-DENY")
        reason = decision.get("reason", "blocked by Qi guardrail")
        super().__init__(f"[{rule_id}] {reason}")


def _utc_iso_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


class QiToolGuard:
    """Deterministic, bounded, fail-closed guardrail middleware for LLM / MCP tools.

    Supports:
    - Direct Python decorator: ``@guard.protect("run_sql", ...)``
    - OpenAI tool-call adapter: ``guard.check_openai_tool_call(tool_call)``
    - MCP ``tools/call`` adapter: ``guard.check_mcp_call(name, arguments)``
    - Append-only JSONL audit export compatible directly with ``qi replay --dataset``
    """

    def __init__(
        self,
        runtime: Optional[QiRuntime] = None,
        *,
        tenant_id: str = "agent-default",
        policy_function: str = "check_tool_call",
        timeout_ms: int = 100,
        max_instructions: int = 2_000_000,
        fail_closed: bool = True,
        audit_jsonl_path: Optional[str | Path] = None,
        clock_fn: Optional[Callable[[], str]] = None,
    ) -> None:
        self._owns_runtime = runtime is None
        self._rt = runtime if runtime is not None else QiRuntime()
        self._reg = self._rt.registry()
        self.tenant_id = tenant_id
        self.policy_function = policy_function
        self.timeout_ms = timeout_ms
        self.max_instructions = max_instructions
        self.fail_closed = fail_closed
        self._audit_path = Path(audit_jsonl_path) if audit_jsonl_path is not None else None
        self._clock_fn = clock_fn or _utc_iso_now
        self._seq = 0
        self._lock = threading.Lock()

    @property
    def registry(self):
        return self._reg

    def load_policy_source(
        self,
        source: str,
        *,
        version: str = "v1",
        include_std: str = "auto",
    ) -> Dict[str, Any]:
        return self._reg.deploy(self.tenant_id, version, source, include_std=include_std)

    def load_signed_artifact(
        self,
        envelope: Dict[str, Any],
        trusted_public_key_hex: str,
    ) -> Dict[str, Any]:
        return self._reg.deploy_signed_artifact(envelope, trusted_public_key_hex)

    def enable_auto_rollback(self, max_consecutive_failures: int = 2) -> Dict[str, Any]:
        return self._reg.set_auto_rollback(
            self.tenant_id,
            max_consecutive_failures=max_consecutive_failures,
            rollback_on_limit_exceeded=True,
            rollback_on_source_failure=True,
        )

    def rollback(self) -> Dict[str, Any]:
        return self._reg.rollback(self.tenant_id)

    def normalize_call(
        self,
        tool: str,
        arguments: Dict[str, Any],
    ) -> Dict[str, Any]:
        """Normalizes arbitrary tool arguments into the canonical Qi ``ToolCall`` struct."""
        now_utc = str(arguments.get("now_utc") or self._clock_fn())
        return {
            "tool": tool,
            "target": str(arguments.get("target", "")),
            "payload": str(
                arguments.get("payload")
                or arguments.get("query")
                or arguments.get("sql")
                or arguments.get("body")
                or ""
            ),
            "amount_usd": str(arguments.get("amount_usd", "0.00")),
            "quantity": int(arguments.get("quantity", 1)),
            "ticket_id": str(arguments.get("ticket_id", "")),
            "now_utc": now_utc,
            "expires_utc": str(arguments.get("expires_utc") or now_utc),
            "classification": str(arguments.get("classification", "internal")),
        }

    def evaluate(
        self,
        tool: str,
        arguments: Dict[str, Any],
        *,
        case_id: Optional[str] = None,
    ) -> Tuple[Dict[str, Any], Dict[str, Any]]:
        """Evaluates a proposed tool call and returns ``(decision, invocation_meta)``."""
        call_struct = self.normalize_call(tool, arguments)
        with self._lock:
            self._seq += 1
            rec_id = case_id or f"audit-{self._seq:05d}"

        try:
            res = self._reg.invoke(
                self.tenant_id,
                self.policy_function,
                [call_struct],
                timeout_ms=self.timeout_ms,
                max_instructions=self.max_instructions,
            )
            decision = dict(res["value"])
            meta = {
                "id": rec_id,
                "tenant_id": self.tenant_id,
                "rule_version": res.get("rule_version"),
                "bundle_sha256": res.get("bundle_sha256"),
                "outcome": "ok",
                "usage": res.get("usage"),
            }
            self._write_audit_record(rec_id, call_struct, "ok", decision, meta)
            return decision, meta
        except QiInvocationError as err:
            fail_decision = {
                "allow": not self.fail_closed,
                "policy_version": "fail-closed",
                "risk_level": "CRITICAL",
                "rule_id": f"GUARDRAIL-{err.outcome.upper()}",
                "reason": f"policy engine aborted ({err.outcome}): {err}",
                "computed_total_usd": "0.00",
            }
            meta = {
                "id": rec_id,
                "tenant_id": self.tenant_id,
                "outcome": err.outcome,
                "code": err.payload.get("code"),
                "audit": err.payload.get("audit"),
            }
            self._write_audit_record(rec_id, call_struct, err.outcome, None, meta)
            return fail_decision, meta

    def _write_audit_record(
        self,
        rec_id: str,
        call_struct: Dict[str, Any],
        outcome: str,
        decision: Optional[Dict[str, Any]],
        meta: Dict[str, Any],
    ) -> None:
        if self._audit_path is None:
            return
        record: Dict[str, Any] = {
            "id": rec_id,
            "function": self.policy_function,
            "args": [call_struct],
            "expected_outcome": outcome,
            "meta": {
                "tenant_id": meta.get("tenant_id"),
                "rule_version": meta.get("rule_version"),
                "bundle_sha256": meta.get("bundle_sha256"),
            },
        }
        if decision is not None:
            record["expected"] = decision
        line = json.dumps(record, ensure_ascii=False)
        with self._lock:
            self._audit_path.parent.mkdir(parents=True, exist_ok=True)
            with self._audit_path.open("a", encoding="utf-8") as fh:
                fh.write(line + "\n")

    def check_mcp_call(
        self,
        tool_name: str,
        arguments: Dict[str, Any],
        *,
        case_id: Optional[str] = None,
    ) -> Dict[str, Any]:
        """Checks an MCP `tools/call` payload; raises `ToolBlockedError` if denied."""
        decision, _ = self.evaluate(tool_name, arguments, case_id=case_id)
        if not decision.get("allow", False):
            raise ToolBlockedError(decision)
        return decision

    def check_openai_tool_call(
        self,
        tool_call: Dict[str, Any],
        *,
        case_id: Optional[str] = None,
    ) -> Dict[str, Any]:
        """Checks an OpenAI function tool_call dict (`{function: {name, arguments}}`)."""
        fn = tool_call.get("function") or {}
        name = str(fn.get("name", ""))
        raw_args = fn.get("arguments", "{}")
        parsed_args = json.loads(raw_args) if isinstance(raw_args, str) else dict(raw_args or {})
        return self.check_mcp_call(name, parsed_args, case_id=case_id or tool_call.get("id"))

    def protect(self, tool_name: str) -> Callable[[Callable[..., Any]], Callable[..., Any]]:
        """Decorator gating a Python tool handler with Qi policy verification."""
        def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
            def wrapped(**kwargs: Any) -> Any:
                self.check_mcp_call(tool_name, kwargs)
                return fn(**kwargs)
            wrapped.__name__ = fn.__name__
            wrapped.__doc__ = fn.__doc__
            return wrapped
        return decorator

    def close(self) -> None:
        self._reg.close()

    def __enter__(self) -> "QiToolGuard":
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()
