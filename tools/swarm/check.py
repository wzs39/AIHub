"""Run real Docker, network and model file/skill checks against an isolated fixture."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import secrets
import shlex
import shutil
import tempfile
import time
import uuid

from runtime import container_command, execute, redact, stop_container


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--state", type=Path, required=True)
    parser.add_argument("--models", action="store_true", help="Make real authenticated CLI calls")
    parser.add_argument("--project", type=Path, help="Optional existing checkout to diagnose read access")
    parser.add_argument("--file", help="Relative UTF-8 project file to compare in shell and both CLI tools")
    parser.add_argument("--host-url", default="", help="Optional container-accessible health URL")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--long", action="store_true", help="Run a real Docker command longer than 15 minutes")
    group.add_argument("--cancel", action="store_true", help="Start and cancel a real Docker process tree")
    options = parser.parse_args()
    if bool(options.project) != bool(options.file):
        parser.error("--project and --file must be used together")
    root = options.state.resolve()
    root.mkdir(parents=True, exist_ok=True)
    fixture = Path(tempfile.mkdtemp(prefix="probe-", dir=root))
    project = fixture / "workspace"
    target = project / "project" / "nested" / "deep" / "value.txt"
    target.parent.mkdir(parents=True)
    marker = "aihub-" + secrets.token_hex(12)
    target.write_text(marker, encoding="utf-8")
    relative = target.relative_to(project).as_posix()
    failed = []

    def run(engine, mode, label, extra, prompt="", network=True, timeout=180, cancel=lambda: "",
            work=None, private=False):
        name = f"aihub-probe-{uuid.uuid4().hex}"
        exchange = fixture / label
        exchange.mkdir()
        (exchange / "inbox.json").write_text("[]", encoding="utf-8")
        observed, messages = [], []

        def emit(kind, event):
            observed.append((kind, event))
            if mode == "version" and kind == "usage_unavailable":
                return
            if private and kind in ("output", "unstructured_output"):
                return
            print(json.dumps({"probe": label, "event": kind, **event}, ensure_ascii=True), flush=True)

        def receive(item):
            messages.append(item)

        try:
            args = container_command(root, work or project, exchange, name, engine, mode, extra, network)
            answer, _ = execute(args, prompt, engine, name, exchange, emit, receive, cancel, timeout, 0)
            return answer, observed, messages
        finally:
            if not stop_container(name):
                raise RuntimeError(f"Unable to confirm cleanup of {name}")

    def model(engine):
        tool = "native read_file (not shell)" if engine == "gemini" else "AIHub MCP read_file (not shell)"
        skill = "Call activate_skill for aihub-collaboration." if engine == "gemini" else "Use $aihub-collaboration."
        prompt = (f"{skill} Follow its environment probe instructions. "
                  f"Call open_protocol and receive. Use {tool} to read {probe_relative}. "
                  "Use send as the probe skill instructs. Reply with the first non-empty line exactly, "
                  "without quoting or commentary.")
        answer, events, messages = run(engine, "read", engine, [""], prompt, work=probe_root,
                                       private=bool(options.project))
        if expected not in answer:
            raise RuntimeError("The exact deep-file content was not returned")
        if engine == "gemini":
            if not any(k == "tool_result" and e.get("tool") == "read_file" and e.get("result") == "success"
                       for k, e in events):
                raise RuntimeError("No successful Gemini native read_file event")
        elif not any(item.get("read") == canonical_relative for item in messages):
            raise RuntimeError("No Codex file-tool read receipt")
        if not any(item.get("ack") is True for item in messages):
            raise RuntimeError("No inbox receipt")
        if not any("AIHUB_SKILL_CHECK_V1" in item.get("text", "") for item in messages):
            raise RuntimeError("No skill-only marker sent through MCP")

    def check(label, fn):
        try:
            fn()
            print(json.dumps({"probe": label, "result": "pass"}), flush=True)
        except Exception as error:
            failed.append(label)
            print(json.dumps({"probe": label, "result": "fail", "error": redact(error)}), flush=True)

    if options.long:
        started = time.monotonic()
        check("long", lambda: run("command", "verify", "long", [
            "set -eu; for i in $(seq 1 31); do echo alive-$i; sleep 30; done; echo completed"
        ], network=False, timeout=1050))
        print(json.dumps({"probe": "long", "elapsed_seconds": int(time.monotonic() - started)}))
        return int(bool(failed))
    if options.cancel:
        started = time.monotonic()
        try:
            run("command", "verify", "cancel", ["sleep 300 & echo child-started; wait"],
                network=False, cancel=lambda: "Probe cancelled" if time.monotonic() - started > 5 else "")
        except RuntimeError as error:
            if str(error) != "Probe cancelled":
                raise
            print(json.dumps({"probe": "cancel", "result": "pass"}))
            return 0
        raise RuntimeError("Cancellation did not interrupt the worker")

    probe_root, probe_relative, canonical_relative, expected = project, relative, relative, marker
    if options.project:
        probe_root = options.project.resolve(strict=True)
        path = (probe_root / options.file).resolve(strict=True)
        if Path(options.file).is_absolute() or not path.is_relative_to(probe_root) or not path.is_file():
            raise SystemExit("The requested file escapes the project bind or is not a regular file")
        if path.stat().st_size > 65536:
            raise SystemExit("Select a diagnostic text file no larger than 64 KiB")
        probe_relative = Path(options.file).as_posix()
        canonical_relative = path.relative_to(probe_root).as_posix()
        expected = next((line.strip() for line in path.read_text(encoding="utf-8").splitlines() if line.strip()), "")
        if not 1 <= len(expected) <= 500:
            raise SystemExit("Select a file with a non-empty first line at most 500 characters long")
        quoted = shlex.quote(probe_relative)
        check("project-path", lambda: run("command", "read", "project-path", [
            f"set -eu; id; pwd; stat -c '%a %u:%g %n' -- {quoted}; "
            f"readlink -f -- {quoted}; test -r {quoted}; "
            "awk '$5 ~ /^\\/workspace/ {print $5}' /proc/self/mountinfo; "
            f"git check-ignore -v -- {quoted} || true"
        ], work=probe_root, network=False))

    def shell_check():
        run("command", "verify", "bind", [
            f"set -eu; id; pwd; stat -c '%a %u:%g %n' /workspace {relative}; "
            f"test \"$(cat {relative})\" = {marker}; printf host-write > host.txt; "
            "awk '$5 ~ /^\\/workspace/ {print $5}' /proc/self/mountinfo"
        ], network=False)
        written = project / "host.txt"
        if written.read_text(encoding="utf-8") != "host-write":
            raise RuntimeError("Container write did not appear on the host")
        written.write_text("host-can-edit", encoding="utf-8")

    check("bind", shell_check)
    network_checks = {
        "dns": "getent ahostsv4 github.com >/dev/null",
        "git": "git ls-remote --exit-code https://github.com/git/git.git HEAD >/dev/null",
        "npm": "npm ping --fetch-retries=0",
        "openai-tls": "curl -sS -o /dev/null https://api.openai.com/v1/models",
        "google-tls": "curl -sS -o /dev/null https://aiplatform.googleapis.com/",
    }
    if options.host_url:
        network_checks["host-service"] = "curl -sS -o /dev/null -w '%{http_code}\\n' -- " + shlex.quote(options.host_url)
    with ThreadPoolExecutor(max_workers=4) as pool:
        futures = [
            pool.submit(check, label, lambda label=label, cmd=cmd:
                        run("command", "read", label, [cmd], timeout=45))
            for label, cmd in network_checks.items()
        ]
        futures.extend(pool.submit(check, engine + "-version", lambda engine=engine:
                                   run(engine, "version", engine + "-version", [], timeout=60))
                       for engine in ("codex", "gemini"))
        for future in futures:
            future.result()
    if options.models:
        with ThreadPoolExecutor(max_workers=2) as pool:
            futures = [pool.submit(check, engine, lambda engine=engine: model(engine))
                       for engine in ("codex", "gemini")]
            for future in futures:
                future.result()
    shutil.rmtree(fixture)
    return int(bool(failed))


if __name__ == "__main__":
    raise SystemExit(main())
