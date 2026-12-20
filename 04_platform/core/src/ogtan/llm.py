"""Minimal OpenAI-compatible chat client for the local llama-server.

Local-first policy: callers use this client by default; Claude is the exception
(see CLAUDE.md and 00_docs/specs/resource-partitioning.md).
"""

from __future__ import annotations

from dataclasses import dataclass

import httpx

DEFAULT_BASE_URL = "http://127.0.0.1:8080"
DEFAULT_MODEL = "qwen3.6-35b-a3b"


@dataclass(frozen=True)
class ChatResult:
    content: str
    reasoning: str
    completion_tokens: int
    gen_tokens_per_second: float | None


class LocalLLMClient:
    """Talks to llama-server (`07_scripts/start-llm.ps1`)."""

    def __init__(
        self,
        base_url: str = DEFAULT_BASE_URL,
        model: str = DEFAULT_MODEL,
        timeout: float = 180.0,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self.model = model
        self._client = httpx.Client(base_url=base_url, timeout=timeout, transport=transport)

    def close(self) -> None:
        self._client.close()

    def healthy(self) -> bool:
        try:
            r = self._client.get("/health")
            return r.status_code == 200 and r.json().get("status") == "ok"
        except (httpx.HTTPError, ValueError):
            return False

    def chat(
        self,
        prompt: str,
        *,
        thinking: bool = False,
        max_tokens: int = 512,
        system: str | None = None,
    ) -> ChatResult:
        """Send one chat turn. thinking=False by default so short budgets still yield an answer."""
        messages: list[dict[str, str]] = []
        if system:
            messages.append({"role": "system", "content": system})
        messages.append({"role": "user", "content": prompt})
        payload = {
            "model": self.model,
            "messages": messages,
            "max_tokens": max_tokens,
            "chat_template_kwargs": {"enable_thinking": thinking},
        }
        r = self._client.post("/v1/chat/completions", json=payload)
        r.raise_for_status()
        data = r.json()
        msg = data["choices"][0]["message"]
        timings = data.get("timings") or {}
        return ChatResult(
            content=msg.get("content") or "",
            reasoning=msg.get("reasoning_content") or "",
            completion_tokens=data.get("usage", {}).get("completion_tokens", 0),
            gen_tokens_per_second=timings.get("predicted_per_second"),
        )
