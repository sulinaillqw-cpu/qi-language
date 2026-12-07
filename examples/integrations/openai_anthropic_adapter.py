"""Drop-in Qi Language deterministic guardrail adapters for OpenAI, Anthropic, and LangGraph/FastAPI.

Zero external Python dependencies: operates directly on standard OpenAI `tool_calls`,
Anthropic `tool_use` content blocks, and plain Python / FastAPI / LangGraph tool callables.
"""
from __future__ import annotations

import functools
import json
from typing import Any, Callable, Dict, Optional

from qi_runtime.guardrail import QiToolGuard, ToolBlockedError


def guard_openai_tool_call(
    guard: QiToolGuard,
    tool_call: Dict[str, Any],
    executor: Callable[[str, Dict[str, Any]], Any],
) -> Dict[str, Any]:
    """Intercept an OpenAI Chat Completions / Agents SDK `tool_call` object before execution.

    Returns a standard OpenAI `role: "tool"` message dict. Blocked calls NEVER invoke `executor`.
    """
    call_id = str(tool_call.get("id", ""))
    fn_block = tool_call.get("function") or {}
    tool_name = str(fn_block.get("name", ""))
    raw_args = fn_block.get("arguments", "{}")
    args = json.loads(raw_args) if isinstance(raw_args, str) else dict(raw_args or {})

    try:
        decision = guard.check_mcp_call(tool_name, args, case_id=call_id or None)
    except ToolBlockedError as blocked:
        return {
            "role": "tool",
            "tool_call_id": call_id,
            "name": tool_name,
            "content": json.dumps(
                {
                    "blocked": True,
                    "rule_id": blocked.decision.get("rule_id"),
                    "risk_level": blocked.decision.get("risk_level"),
                    "reason": blocked.decision.get("reason"),
                }
            ),
        }

    result = executor(tool_name, args)
    return {
        "role": "tool",
        "tool_call_id": call_id,
        "name": tool_name,
        "content": json.dumps({"blocked": False, "rule_id": decision.get("rule_id"), "result": result}),
    }


def guard_anthropic_tool_use(
    guard: QiToolGuard,
    tool_use_block: Dict[str, Any],
    executor: Callable[[str, Dict[str, Any]], Any],
) -> Dict[str, Any]:
    """Intercept an Anthropic Messages API `tool_use` block before execution.

    Returns a standard Anthropic `tool_result` content block with `is_error=True` on deny.
    """
    tool_use_id = str(tool_use_block.get("id", ""))
    tool_name = str(tool_use_block.get("name", ""))
    args = dict(tool_use_block.get("input") or {})

    try:
        decision = guard.check_mcp_call(tool_name, args, case_id=tool_use_id or None)
    except ToolBlockedError as blocked:
        return {
            "type": "tool_result",
            "tool_use_id": tool_use_id,
            "is_error": True,
            "content": (
                f"[QI GUARDRAIL BLOCKED] rule={blocked.decision.get('rule_id')} "
                f"risk={blocked.decision.get('risk_level')} reason={blocked.decision.get('reason')}"
            ),
        }

    result = executor(tool_name, args)
    return {
        "type": "tool_result",
        "tool_use_id": tool_use_id,
        "is_error": False,
        "content": json.dumps({"rule_id": decision.get("rule_id"), "result": result}),
    }


def qi_guarded_tool(
    guard: QiToolGuard,
    *,
    tool_name: Optional[str] = None,
    arg_mapper: Optional[Callable[..., Dict[str, Any]]] = None,
) -> Callable[[Callable[..., Any]], Callable[..., Any]]:
    """Decorator for FastAPI endpoints, LangGraph `@tool` functions, or plain Python tools."""

    def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
        resolved_name = tool_name or fn.__name__

        @functools.wraps(fn)
        def wrapper(*args: Any, **kwargs: Any) -> Any:
            payload = arg_mapper(*args, **kwargs) if arg_mapper else dict(kwargs)
            guard.check_mcp_call(resolved_name, payload)
            return fn(*args, **kwargs)

        return wrapper

    return decorator
