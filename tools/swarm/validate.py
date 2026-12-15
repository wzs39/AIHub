"""Exercise the real daemon, both models, Git integration and cursor replay."""

import argparse
import json
from pathlib import Path
import tempfile
import time
import urllib.request
import uuid

from service import git
from runtime import docker


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--state", type=Path, required=True)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--long", action="store_true")
    group.add_argument("--cancel", action="store_true")
    group.add_argument("--interrupt", action="store_true")
    parser.add_argument("--parallel", action="store_true")
    options = parser.parse_args()
    config = json.loads((options.state / "service.json").read_text(encoding="utf-8"))
    repo = Path(tempfile.mkdtemp(prefix="aihub-real-"))
    value = repo / "work" / "nested" / "deep" / "value.txt"
    value.parent.mkdir(parents=True)
    value.write_bytes(b"forty-two\n")
    git(repo, "init", "--quiet")
    git(repo, "add", ".")
    git(repo, "commit", "--quiet", "-m", "Fixture")
    value.write_bytes(b"host has pending work\n")
    base = git(repo, "rev-parse", "HEAD")
    ident = uuid.uuid4().hex

    def api(op, **payload):
        body = json.dumps({"op": op, "root": str(repo), "id": ident, **payload}).encode("utf-8")
        request = urllib.request.Request(f"http://127.0.0.1:{config['port']}/rpc", body, {
            "Authorization": "Bearer " + config["token"], "Content-Type": "application/json",
        })
        with urllib.request.urlopen(request, timeout=15) as response:
            return json.load(response)

    command = "set -eu; python3 -c \"from pathlib import Path; assert Path('result.txt').read_bytes() == b'FORTY-TWO\\n'\"; echo acceptance-content-matches"
    if options.long or options.cancel or options.interrupt:
        command += "; for i in $(seq 1 31); do echo acceptance-heartbeat-$i; sleep 30; done"
    params = {
        "goal": "First assign Gemini a read-only task to use its file tool on work/nested/deep/value.txt "
                "and send, using the AIHub send MCP tool, its exact content to the dependent task. "
                "Then assign Codex a dependent implementation task to call the AIHub receive tool, "
                "read the same file with AIHub read_file, and write the text FORTY-TWO followed by "
                "exactly one LF to result.txt at the repository root. Keep the fixture otherwise unchanged.",
        "verify": command, "limits": {"deadline": 2500, "test_timeout": 1100, "calls": 10,
                                     "retries": 0 if options.interrupt else 1},
    }
    if options.parallel:
        params["goal"] += (" Add a separate independent read-only Codex task to inspect the fixture's "
                           "file layout and report what paths the implementation should avoid changing. "
                           "Make implementation depend on both analysis tasks.")
    initial = api("submit", **params)
    duplicate = api("submit", **params)
    assert initial["id"] == duplicate["id"] == ident
    print(json.dumps({"job": ident, "project": str(repo), "base": base}), flush=True)
    cursor = 0
    saw_live = False
    disconnected = False
    replayed = False
    first_test = None
    last_test = None
    saw_cancel_signal = False
    killed = False
    committed = {}
    parallel = False
    started = time.monotonic()
    while time.monotonic() - started < 2500:
        result = api("status", after=cursor)
        job = result["job"]
        parallel |= len([task for task in job["active"].values() if task in job["tasks"]]) > 1
        if result["events"]:
            replayed |= disconnected
        for event in result["events"]:
            cursor = event["seq"]
            kind = event["kind"]
            fields = event["data"]
            if kind not in {"output", "heartbeat", "diagnostic", "tool", "tool_result", "unstructured_output"}:
                print(json.dumps({"seq": cursor, "event": kind, **fields}, ensure_ascii=True), flush=True)
            if job["state"] not in {"completed", "failed", "cancelled"}:
                saw_live |= kind in {"tool", "output", "test_output"}
            if kind == "test_output":
                first_test = first_test if first_test is not None else event["at"]
                last_test = event["at"]
            if kind == "test_output" and options.cancel and not saw_cancel_signal:
                api("cancel")
                saw_cancel_signal = True
            if kind == "test_output" and options.interrupt and not killed:
                worker = next(name for name, task in job["active"].items() if task == "verify")
                committed = {key: (task["attempts"], task.get("commit")) for key, task in job["tasks"].items()}
                ended = docker(["kill", worker])
                assert ended.returncode == 0, ended.stderr
                killed = True
        if job["state"] in {"completed", "failed", "cancelled"} and len(result["events"]) < 250:
            break
        if saw_live and not disconnected:
            time.sleep(12)
            disconnected = True
        time.sleep(1)
    assert saw_live and replayed, "No live events or cursor replay observed"
    if options.cancel:
        assert job["state"] == "cancelled" and not job["active"], job.get("error")
    elif options.interrupt:
        assert killed and job["state"] == "failed" and not job["active"], job.get("error")
        assert all(task["status"] == "done" and (task["attempts"], task.get("commit")) == committed[key]
                   for key, task in job["tasks"].items())
    else:
        assert job["state"] == "completed", job.get("error")
        assert any(task["depends_on"] for task in job["tasks"].values())
        assert {task["engine"] for task in job["tasks"].values()} == {"gemini", "codex"}
        assert any(message["kind"] == "handoff" and message["from"] in job["tasks"]
                   and message["text"] == "forty-two\n" and any(
            item["state"] == "presented" for item in message["delivery"].values()
        ) for message in job["messages"])
        imported = api("import")
        assert api("import") == imported
        assert git(repo, "show", imported["branch"] + ":result.txt") == "FORTY-TWO"
        assert git(repo, "rev-parse", "HEAD") == base
    assert value.read_text(encoding="utf-8") == "host has pending work\n"
    if options.parallel:
        assert parallel, "Independent CLI workers did not overlap"
    if options.long:
        assert last_test is not None and last_test - first_test >= 900, "No acceptance output after 15 minutes"
    print(json.dumps({"job": ident, "result": job["state"], "elapsed_seconds": int(time.monotonic() - started),
                      "live": saw_live, "cursor_replay": replayed, "host_edit_preserved": True}), flush=True)


if __name__ == "__main__":
    main()
