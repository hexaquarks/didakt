#!/usr/bin/env -S python3 -I
"""Offline Copilot SDK peer for the synthetic spectrum paper."""

import json
import os
import sys
from pathlib import Path


HOME = Path.home()
LOGIN = "test-reader"
ACCOUNT = {
    "accountId": "fixture",
    "kind": "gitHub",
    "login": LOGIN,
    "host": "https://github.com",
    "supportsInference": True,
}


def emit(**fields):
    payload = json.dumps({"jsonrpc": "2.0", **fields}).encode()
    header = f"Content-Length: {len(payload)}\r\n\r\n".encode()
    sys.stdout.buffer.write(header + payload)
    sys.stdout.buffer.flush()


def stream_answer(session):
    def event(kind, **data):
        item = {
            "id": kind,
            "agentId": "",
            "timestamp": "2026-01-01T00:00:00Z",
            "type": kind,
            "data": data,
        }
        emit(method="session.event", params={"sessionId": session, "event": item})

    content = json.dumps({
        "passages": [{"text": "The peak is 500 nanometers.", "pages": [1]}],
        "evidence_limit": "",
    })
    event("assistant.turn_start", turnId="turn", model="auto")
    event("session.auto_mode_resolved", chosenModel="fixture-model")
    event("assistant.message_delta", messageId="answer", deltaContent=content)
    event(
        "assistant.message",
        messageId="answer",
        serviceRequestId="primary",
        originatingMessageId="request",
        turnId="turn",
        model="fixture-model",
        content=content,
    )
    event("assistant.turn_end", turnId="turn", model="fixture-model")
    event(
        "assistant.usage",
        serviceRequestId="primary",
        model="fixture-model",
        responseModel="fixture-model",
        finishReason="stop",
    )
    event("session.idle", mode="interactive")


class Peer:
    session = None
    activated = False
    challenged = False

    def respond(self, method, params):
        if method == "connect":
            return dict(ok=True, protocolVersion=4, version="fixture")
        if method == "auth.getStatus":
            if (HOME / "provider.json").exists():
                return dict(isAuthenticated=True, authType="user", login=LOGIN, host=ACCOUNT["host"])

            # A gh login must never substitute for the saved Copilot user.
            return dict(isAuthenticated=True, authType="gh-cli", login="other", host=ACCOUNT["host"])
        if method == "account.authenticate.begin":
            assert params == dict(kind="gitHub", method="device-code")
            return dict(flowId="fixture")
        if method == "account.authenticate.advance":
            assert params["flowId"] == "fixture"
            if self.challenged:
                return dict(kind="completed", account=ACCOUNT)

            self.challenged = True
            return dict(
                kind="device-code",
                expiresIn=900,
                interval=5,
                userCode="ABCD-EFGH",
                verificationUri="https://github.com/login/device",
            )
        if method == "account.list":
            return [ACCOUNT]

        return self.session_result(method, params)

    def session_result(self, method, params):
        if method == "session.create":
            assert "500 nanometers" not in str(params)
            self.session = params["sessionId"]
            self.model = params.get("model")
            self.activated = (HOME / "provider.json").exists()
            return dict(sessionId=self.session)

        assert params["sessionId"] == self.session
        if method in ("session.options.update", "session.detach"):
            return dict(success=True)
        if method == "session.account.setActive":
            assert params["accountId"] == ACCOUNT["accountId"]
            self.activated = True
            return {}

        assert self.activated
        if method == "session.gitHubAuth.getStatus":
            return dict(isAuthenticated=True, authType="user", login=LOGIN, host=ACCOUNT["host"])
        if method == "session.model.list":
            if not (HOME / "offer-auto").exists():
                return dict(list=[])

            github = dict(id="github", kind="copilot", label="Copilot")
            return dict(list=[dict(id="auto", name="Auto", capabilities={}, provider=github)])
        if method == "session.model.getCurrent":
            return dict(modelId=self.model, providerId="github")
        if method == "session.send":
            assert self.model == "auto"
            assert params["responseFormat"]["jsonSchema"]["strict"]
            assert "500 nanometers" in params["prompt"]
            return dict(messageId="request")

        raise AssertionError(method)


def main():
    assert sys.flags.isolated
    assert "PATH" in os.environ
    assert sys.argv[1:] == ["--server", "--stdio", "--no-auto-update"]
    assert "GH_TOKEN" not in os.environ

    peer = Peer()
    stream = sys.stdin.buffer
    while header := stream.readline():
        assert header.startswith(b"Content-Length:")
        size = int(header.split(b":")[1])
        while stream.readline().strip():
            pass

        packet = json.loads(stream.read(size))
        if "id" not in packet:
            continue

        method = packet["method"]
        result = peer.respond(method, packet.get("params", {}))
        emit(id=packet["id"], result=result)
        if method == "session.send":
            stream_answer(peer.session)


if __name__ == "__main__":
    main()
