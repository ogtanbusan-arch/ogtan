import json

import httpx

from ogtan.llm import LocalLLMClient


def _client(handler):
    return LocalLLMClient(transport=httpx.MockTransport(handler))


def test_chat_disables_thinking_by_default():
    seen = {}

    def handler(request: httpx.Request) -> httpx.Response:
        seen["body"] = json.loads(request.content)
        return httpx.Response(
            200,
            json={
                "choices": [{"message": {"content": "안녕", "reasoning_content": None}}],
                "usage": {"completion_tokens": 3},
                "timings": {"predicted_per_second": 41.5},
            },
        )

    result = _client(handler).chat("hi")
    assert seen["body"]["chat_template_kwargs"] == {"enable_thinking": False}
    assert result.content == "안녕"
    assert result.reasoning == ""
    assert result.completion_tokens == 3
    assert result.gen_tokens_per_second == 41.5


def test_chat_thinking_and_system_prompt():
    seen = {}

    def handler(request: httpx.Request) -> httpx.Response:
        seen["body"] = json.loads(request.content)
        return httpx.Response(
            200,
            json={"choices": [{"message": {"content": "ok", "reasoning_content": "why"}}]},
        )

    result = _client(handler).chat("q", thinking=True, system="be brief")
    assert seen["body"]["chat_template_kwargs"] == {"enable_thinking": True}
    assert seen["body"]["messages"][0] == {"role": "system", "content": "be brief"}
    assert result.reasoning == "why"
    assert result.gen_tokens_per_second is None


def test_healthy_true_and_false():
    ok = _client(lambda r: httpx.Response(200, json={"status": "ok"}))
    assert ok.healthy() is True

    loading = _client(lambda r: httpx.Response(503, json={"error": "loading"}))
    assert loading.healthy() is False

    def boom(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("down")

    assert _client(boom).healthy() is False
