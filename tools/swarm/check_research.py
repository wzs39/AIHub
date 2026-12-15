"""Verify the live local Streamable HTTP MCP connector without a Google account."""

import json
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen
import uuid

from service import git


def available_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def post(port, path, body, headers=None):
    request = Request(f"http://127.0.0.1:{port}{path}", json.dumps(body).encode("utf-8"),
                      {"Content-Type": "application/json", **(headers or {})})
    with urlopen(request, timeout=10) as response:
        raw = response.read()
        return json.loads(raw) if raw else None


def until_ready(process, callback):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline and process.poll() is None:
        try:
            return callback()
        except (URLError, FileNotFoundError):
            time.sleep(0.1)
    raise RuntimeError("The test service did not start")


def run(state):
    tools = Path(__file__).resolve().parent
    service_port, mcp_port = available_port(), available_port()
    root = state / "fixture"
    root.mkdir()
    service_command = [sys.executable, "-u", str(tools / "service.py"),
                       "--state", str(state), "--port", str(service_port)]
    service = subprocess.Popen(service_command)
    bridge = None

    def config():
        record = json.loads((state / "service.json").read_text(encoding="utf-8"))
        if record["pid"] != service.pid:
            raise FileNotFoundError("Waiting for the restarted service configuration")
        return record

    try:
        cfg = until_ready(service, config)
        bridge = subprocess.Popen(["uv", "run", "--locked", "--script", str(tools / "research_mcp.py"),
                                   "--state", str(state), "--port", str(mcp_port)])

        def rpc(job_id, op, **args):
            return post(service_port, "/rpc", {"op": op, "id": job_id, "root": str(root), **args},
                        {"Authorization": f"Bearer {cfg['token']}"})

        def mcp(method, params=None, *, notify=False):
            request = {"jsonrpc": "2.0", "method": method}
            if params is not None:
                request["params"] = params
            if not notify:
                request["id"] = 1
            return post(mcp_port, "/mcp", request, {
                "Accept": "application/json, text/event-stream", "MCP-Protocol-Version": "2025-11-25",
            })

        handshake = until_ready(bridge, lambda: mcp("initialize", {
            "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "aihub-check", "version": "1"},
        }))
        assert handshake["result"]["protocolVersion"] == "2025-11-25", handshake
        mcp("notifications/initialized", notify=True)
        assert {tool["name"] for tool in mcp("tools/list")["result"]["tools"]} == {
            "get_research_task", "report_research_progress", "submit_research_report",
        }

        def call(name, ticket, **args):
            response = mcp("tools/call", {"name": name, "arguments": {"ticket": ticket, **args}})
            return response["result"]

        # A browser ticket may only access one question and cannot call desktop operations.
        try:
            post(service_port, "/rpc", {"op": "list", "root": str(root)},
                 {"Authorization": f"Bearer {cfg['research_token']}"})
        except HTTPError as error:
            with error:
                assert error.code == 401
        else:
            raise AssertionError("The bridge token authenticated to the desktop API")

        job_id = uuid.uuid4().hex
        question = "Which official specification defines Server-Sent Events?"
        params = dict(mode="research", research_query=question)
        assert rpc(job_id, "submit", **params)["state"] == "research_queued"
        assert rpc(job_id, "submit", **params)["id"] == job_id
        ticket = rpc(job_id, "research_prompt")["ticket"]
        forged = uuid.uuid4().hex + ticket[32:]
        assert call("get_research_task", forged)["isError"]
        intake = call("get_research_task", ticket)
        assert not intake.get("isError"), json.dumps(intake).replace(ticket, "[ticket]")
        assert intake["structuredContent"]["question"] == question
        first = rpc(job_id, "status")
        cursor = first["events"][-1]["seq"]
        assert first["job"]["state"] == "researching"
        service.terminate()
        service.wait(timeout=10)
        service = subprocess.Popen(service_command)
        cfg = until_ready(service, config)
        assert call("get_research_task", ticket)["structuredContent"]["question"] == question
        assert call("report_research_progress", ticket, note="Checked the WHATWG index.")["structuredContent"]["received"]
        source = {"title": "HTML Living Standard", "url": "https://html.spec.whatwg.org/multipage/server-sent-events.html"}
        report = "The WHATWG HTML Living Standard defines server-sent events."
        invalid = call("submit_research_report", ticket, report=report,
                       sources=[{"title": "Invalid source", "url": "http://127.0.0.1/private"}])
        assert invalid["isError"]
        for _ in range(2):
            assert call("submit_research_report", ticket, report=report, sources=[source])["structuredContent"]["received"]
        restored = rpc(job_id, "status", after=cursor)
        assert [event["kind"] for event in restored["events"]] == ["research_progress", "research_saved"]
        job = restored["job"]
        assert job["state"] == "completed" and not job["active"] and not job.get("bundle") and job["calls"] == 0
        assert job["research_report"] == {"text": report, "sources": [source]}
        assert ticket not in json.dumps(restored) and not (state / "work").exists()
        assert call("get_research_task", ticket)["isError"]

        git(root, "init", "--quiet")
        git(root, "commit", "--allow-empty", "--quiet", "-m", "Fixture")
        mixed = uuid.uuid4().hex
        assert rpc(mixed, "submit", mode="mixed", research_query=question,
                   goal="Private development context", verify="true")["state"] == "research_queued"
        mixed_ticket = rpc(mixed, "research_prompt")["ticket"]
        public = call("get_research_task", mixed_ticket)["structuredContent"]
        assert set(public) == {"question", "expires_at"} and public["question"] == question
        assert call("submit_research_report", mixed_ticket, report=report, sources=[source])["structuredContent"]["received"]
        assert rpc(mixed, "status")["job"]["state"] == "research_ready"
        assert not (state / "work").exists()
        rpc(mixed, "cancel")
        assert call("submit_research_report", mixed_ticket, report=report, sources=[source])["isError"]
        print("PASS MCP 2025-11-25 discovery, scoped intake, restart, progress, report replay, and cancellation")
    finally:
        for process in (bridge, service):
            if process is not None and process.poll() is None:
                if sys.platform == "win32" and process is bridge:
                    subprocess.run(["taskkill", "/F", "/T", "/PID", str(process.pid)],
                                   check=True, stdout=subprocess.DEVNULL)
                else:
                    process.terminate()
                process.wait(timeout=10)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="aihub-mcp-check-") as directory:
        run(Path(directory))
