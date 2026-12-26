#!/usr/bin/env python3
"""Codex command hook for a local IronMem worker (macOS/Linux)."""
import fcntl
import hashlib
import http.client
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def worker(path, body=None, timeout=15):
    connection = http.client.HTTPConnection("127.0.0.1", int(os.getenv("IRONMEM_PORT", "37778")), timeout)
    try:
        if body is None:
            connection.request("GET", path)
        else:
            connection.request("POST", path, json.dumps(body), {"Content-Type": "application/json"})
        response = connection.getresponse()
        if response.status != 200:
            raise RuntimeError(f"{path} returned HTTP {response.status}")
        return json.load(response)
    finally:
        connection.close()


def project_root(cwd):
    if not isinstance(cwd, str) or not os.path.isabs(cwd):
        raise ValueError("missing absolute hook cwd")
    root = subprocess.run(["git", "-C", cwd, "rev-parse", "--show-toplevel"],
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=False)
    return os.fsdecode(root.stdout).rstrip("\n") if root.returncode == 0 else os.path.realpath(cwd)


def on_start(project, directory):
    binary = os.getenv("IRONMEM_BIN", str(Path.home() / ".ironmem/bin/ironmem"))
    command = [binary]
    if os.getenv("IRONMEM_CONFIG"):
        command += ["--config", os.environ["IRONMEM_CONFIG"]]
    # Serialize cold starts only. Concurrent injections and captures use the live worker.
    with (directory / ".startup").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        try:
            worker("/status", timeout=3)
        except ConnectionRefusedError:
            with (directory.parent / "server.log").open("ab") as log:
                subprocess.Popen(command + ["server"], stdin=subprocess.DEVNULL, stdout=log,
                                 stderr=log, start_new_session=True)
            for _ in range(30):
                time.sleep(0.1)
                try:
                    worker("/status", timeout=3)
                    break
                except ConnectionRefusedError:
                    continue
            else:
                raise RuntimeError("worker did not start")
    subprocess.run(command + ["inject", "--project", project, "--limit", os.getenv("IRONMEM_INJECT_LIMIT", "5")],
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True, timeout=60)


def tool_text(value):
    text = value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)
    return text[:2000]


def digest(value):
    return hashlib.sha256(value.encode()).hexdigest()


def record(hook, mapping):
    if mapping.exists():
        state = json.loads(mapping.read_text())
    else:
        project = project_root(hook.get("cwd"))
        session = worker("/session/start", {"project": project})["session_id"]
        state = {"session_id": session, "project": project}
        with tempfile.NamedTemporaryFile(mode="w", dir=mapping.parent, delete=False) as staged:
            json.dump(state, staged)
        os.replace(staged.name, mapping)
    worker("/event", dict(state, tool=hook["tool_name"], input=tool_text(hook.get("tool_input", {})),
                          output=tool_text(hook.get("tool_response", {}))))


def handle(hook):
    chat = hook.get("session_id")
    event = hook.get("hook_event_name")
    if not isinstance(chat, str) or not chat or event not in (
        "SessionStart", "PostToolUse", "PreCompact", "Stop", "SessionEnd"
    ):
        return
    directory = Path(os.getenv("IRONMEM_CODEX_SESSION_DIR", Path.home() / ".ironmem/codex_sessions"))
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    if event == "SessionStart":
        on_start(project_root(hook.get("cwd")), directory)
        return

    # A single lock file with independent byte-range locks avoids leaking a lock
    # file per chat. The full digest, never the lock offset, identifies its state.
    key = digest(chat)
    turn = hook.get("turn_id")
    segment = digest(turn) if isinstance(turn, str) and turn else "active"
    mapping = directory / f"{key}.{segment}.json"
    with (directory / ".locks").open("a") as lock:
        fcntl.lockf(lock, fcntl.LOCK_EX, 1, int(key[:7], 16))
        if event == "PostToolUse":
            record(hook, mapping)
            return
        message = hook.get("last_assistant_message")
        if (event == "Stop" and os.getenv("IRONMEM_CAPTURE_ASSISTANT") == "1"
                and isinstance(message, str) and message.strip()):
            # Keep the response as quoted evidence. A raw output containing
            # FACT markers would be treated as a new assertion.
            record(dict(hook, tool_name="AssistantResponse",
                        tool_input={"role": "assistant", "message": message[:1500],
                                    "clipped": len(message) > 1500}, tool_response=""), mapping)
        # Some Codex versions omit turn_id on lifecycle events. SessionEnd is
        # terminal even if its payload carries the last turn ID.
        if segment == "active" or event == "SessionEnd":
            pending = directory.glob(f"{key}.*.json")
        else:
            pending = [mapping, directory / f"{key}.active.json"]
        for path in pending:
            if path.is_file():
                state = json.loads(path.read_text())
                if not worker("/session/end", {"session_id": state["session_id"]}, timeout=180)["ok"]:
                    raise RuntimeError("worker could not finalize the session")
                path.unlink()


if __name__ == "__main__":
    os.umask(0o077)
    try:
        handle(json.load(sys.stdin))
    except (OSError, ValueError, KeyError, RuntimeError, http.client.HTTPException, subprocess.SubprocessError) as error:
        # Codex can continue the turn. Keep a diagnostic without logging tool contents.
        print(f"IronMem hook: {type(error).__name__}: {error}", file=sys.stderr)
