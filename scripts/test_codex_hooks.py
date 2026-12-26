#!/usr/bin/env python3
"""Exercise overlapping Codex hook lifecycles against a disposable IronMem worker."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time
from urllib.parse import urlencode
from urllib.request import urlopen

HOOK = Path(__file__).resolve().parents[1] / "hooks/codex/ironmem-hook.py"


def exercise(root, binary):
    project = root / "shared project"
    project.mkdir()
    subprocess.run(["git", "init", "-q", project], check=True)
    subdir = project / "subdir"
    subdir.mkdir()
    database = root / "memory.db"
    settings = root / "settings.json"
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    settings.write_text(json.dumps({
        "port": port, "db_path": str(database), "compression": {"mode": "local"},
        "embedding": {"provider": "none"}, "rerank": {"enabled": False},
        "auto_dream": {"enabled": False}, "observer": {"enabled": False},
    }))
    env = dict(os.environ, HOME=str(root), IRONMEM_BIN=str(binary), IRONMEM_PORT=str(port),
               IRONMEM_CONFIG=str(settings), IRONMEM_CODEX_SESSION_DIR=str(root / "state"))
    # A legacy global pointer must never be adopted by a fresh or resumed chat.
    legacy = root / ".ironmem/current_session"
    legacy.parent.mkdir()
    legacy.write_text("legacy-session")
    url = f"http://127.0.0.1:{port}"

    def hook(event, chat, turn=None, message=None, unavailable=False):
        payload = {"cwd": str(subdir), "session_id": chat, "hook_event_name": event}
        if turn:
            payload["turn_id"] = turn
        if message:
            payload.update(tool_name="TaskUpdate", tool_input={"message": message}, tool_response="ok")
        if event == "Stop" and message:
            payload["last_assistant_message"] = message
        result = subprocess.run([HOOK], input=json.dumps(payload), text=True, capture_output=True,
                                check=True, timeout=30, env=dict(env, IRONMEM_PORT="0") if unavailable else env)
        if unavailable:
            assert result.stderr, "worker failure had no diagnostic"
        else:
            assert not result.stderr, result.stderr

    def observe(chat, turn, fact):
        hook("PostToolUse", chat, turn, fact)

    def fetch(path):
        with urlopen(url + path, timeout=5) as result:
            return json.load(result)

    def recall(word):
        return fetch("/context?" + urlencode({"project": str(project), "query": word, "limit": 1}))["memories"][0]

    process = subprocess.Popen([binary, "--config", settings, "server"], env=env, stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL)
    try:
        for _ in range(100):
            try:
                fetch("/status")
                break
            except OSError:
                time.sleep(.1)
        else:
            raise RuntimeError("test worker did not start")

        amber = "The amberfixture uses the copper channel."
        blue = "The bluefixture uses the indigo channel."
        retry = "The retryfixture uses a separate calibration channel."
        with ThreadPoolExecutor(max_workers=3) as pool:
            list(pool.map(lambda chat: hook("SessionStart", chat), ["a", "b"]))
            futures = [pool.submit(observe, "a", "first", amber),
                       pool.submit(observe, "b", "first", blue),
                       pool.submit(observe, "a", "first", "A routine progress update.")]
            for future in futures:
                future.result()
        hook("SessionStart", "a")  # Repeated startup while a batch is open
        hook("Stop", None)
        hook("Stop", "a", "first", unavailable=True)
        hook("Stop", "a", "first")
        first = recall("amberfixture")
        assert first["summary"] == amber
        observe("a", "second", retry)
        hook("Stop", "a", "first")  # Delayed delivery after the next turn started
        hook("PreCompact", "b")     # Some lifecycle events omit the turn ID
        second = recall("bluefixture")
        assert second["summary"] == blue
        with sqlite3.connect(database) as db:
            active = db.execute("SELECT id FROM sessions WHERE ended_at IS NULL").fetchall()
            assert len(active) == 1
            assert active[0][0] not in (first["session_id"], second["session_id"])
            for memory, count in [(first, 2), (second, 1)]:
                observations = db.execute("SELECT project,input FROM observations WHERE session_id=?",
                                          (memory["session_id"],)).fetchall()
                assert len(observations) == count
                assert all(row[0] == str(project) for row in observations)
                assert any(memory["summary"] in row[1] for row in observations)
                assert not any(("bluefixture" if count == 2 else "amberfixture") in row[1] for row in observations)
            env["IRONMEM_CAPTURE_ASSISTANT"] = "1"
            hook("Stop", "standalone", "third", "proposalfixture")
            env.pop("IRONMEM_CAPTURE_ASSISTANT")
            turns = db.execute("SELECT input FROM observations WHERE tool='AssistantResponse'").fetchall()
            assert len(turns) == 1 and json.loads(turns[0][0])["message"] == "proposalfixture"
            hook("SessionEnd", "a")
            hook("Stop", "a", "second")
            last = recall("retryfixture")
            assert last["summary"] == retry and last["session_id"] == active[0][0]
            assert db.execute("SELECT COUNT(*) FROM sessions").fetchone()[0] == 4
        assert legacy.read_text() == "legacy-session"
        assert not list((root / "state").glob("*.json"))
    finally:
        process.terminate()
        process.wait(timeout=10)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="ironmem-codex-hooks-") as directory:
        exercise(Path(directory).resolve(), args.binary.resolve())
    print("Codex hook isolation, lifecycle, retry, and recall passed")
