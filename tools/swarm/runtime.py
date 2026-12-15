"""Docker transport and event normalization for the two pinned harnesses."""

import json
import os
from pathlib import Path
import queue
import re
import subprocess
import threading
import time

IMAGE = os.environ.get("AIHUB_SWARM_IMAGE", "aihub-swarm:1")
AUTH_ENV = {
    "codex": ["OPENAI_API_KEY"],
    "gemini": ["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GENAI_USE_VERTEXAI",
               "GOOGLE_CLOUD_PROJECT", "GOOGLE_CLOUD_LOCATION", "AIHUB_GEMINI_MODEL"],
}
NETWORK_ENV = ("HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "no_proxy")
HIDDEN = getattr(subprocess, "CREATE_NO_WINDOW", 0)
SECRET = re.compile(
    r"(?i)(bearer\s+|(?:api[_-]?key|access[_-]?token|refresh[_-]?token|password)[\"']?\s*[:=]\s*[\"']?)[^\s\"',;]+"
)


class WorkerExit(RuntimeError):
    def __init__(self, engine, code, detail):
        self.code = code
        super().__init__(f"{engine} exited with code {code}" + (f" · {detail}" if detail else ""))


def redact(value, limit=2000):
    text = str(value)
    for key in ("OPENAI_API_KEY", "GEMINI_API_KEY", "GOOGLE_API_KEY"):
        secret = os.environ.get(key)
        if secret:
            text = text.replace(secret, "[redacted]")
    text = SECRET.sub(r"\1[redacted]", text)
    text = re.sub(r"\b(?:sk-[\w-]{12,}|AIza[\w-]{20,}|ya29\.[\w.-]{15,})", "[redacted]", text)
    text = re.sub(r"(https?://)[^\s/@:]+:[^\s/@]+@", r"\1[redacted]@", text)
    return text[:limit]


def mount(source, target, writable=False):
    source = str(Path(source).resolve(strict=True))
    if "," in source:
        raise ValueError("Docker bind paths containing a comma are unsupported")
    return ["--mount", f"type=bind,source={source},target={target}" + ("" if writable else ",readonly")]


def docker(args, timeout=25):
    return subprocess.run(["docker", *args], capture_output=True, text=True, encoding="utf-8",
                          errors="replace", timeout=timeout, creationflags=HIDDEN)


def stop_container(name):
    try:
        result = docker(["rm", "-f", name], timeout=15)
        return result.returncode == 0 or "No such container" in result.stderr
    except (OSError, subprocess.TimeoutExpired):
        return False


def container_command(root, work, exchange, name, engine, mode, extra, network, *, credentials=True, cache=None):
    args = ["docker", "run", "--rm", "-i", "--name", name, "--label", "local.aihub.swarm=1",
            "--pull=never", "--init", "--read-only", "--cap-drop=ALL",
            "--security-opt=no-new-privileges", "--pids-limit=384", "--memory=4g", "--cpus=2",
            "--tmpfs", "/tmp:rw,exec,nosuid,nodev,size=512m",
            "-e", "GIT_CONFIG_COUNT=1", "-e", "GIT_CONFIG_KEY_0=safe.directory",
            "-e", "GIT_CONFIG_VALUE_0=/workspace",
            *mount(work, "/workspace", mode in ("write", "verify")),
            *mount(exchange, "/exchange", True)]
    if not network:
        args += ["--network", "none"]
    else:
        for key in NETWORK_ENV:
            if os.environ.get(key):
                args += ["-e", key]
        if os.environ.get("AIHUB_CA_CERT"):
            args += mount(os.environ["AIHUB_CA_CERT"], "/ca.pem")
            args += ["-e", "NODE_EXTRA_CA_CERTS=/ca.pem", "-e", "CURL_CA_BUNDLE=/ca.pem",
                     "-e", "GIT_SSL_CAINFO=/ca.pem", "-e", "SSL_CERT_FILE=/ca.pem"]
    git_dir = work / ".git"
    if git_dir.is_dir():
        args += mount(git_dir, "/workspace/.git")
    if cache is not None:
        cache.mkdir(parents=True, exist_ok=True)
        args += mount(cache, "/cache", True)
        args += ["-e", "npm_config_cache=/cache/npm", "-e", "PIP_CACHE_DIR=/cache/pip",
                 "-e", "CARGO_HOME=/cache/cargo"]
    if engine in AUTH_ENV:
        profile = root / "profiles" / engine
        profile.mkdir(parents=True, exist_ok=True)
        args += mount(profile, "/profile", True)
        if credentials:
            for key in AUTH_ENV[engine]:
                if os.environ.get(key):
                    # By-name propagation keeps values out of the host command line.
                    args += ["-e", key]
            adc = os.environ.get("GOOGLE_APPLICATION_CREDENTIALS")
            if engine == "gemini" and adc:
                args += mount(adc, "/google-adc.json")
                args += ["-e", "GOOGLE_APPLICATION_CREDENTIALS=/google-adc.json"]
    return [*args, IMAGE, engine, mode, *extra]


class EventReader:
    def __init__(self, engine, emit, tool_limit):
        self.engine = engine
        self.emit = emit
        self.session = ""
        self.parts = []
        self.size = 0
        self.tokens = 0
        self.usage_reported = False
        self.tool_limit = tool_limit
        self.tool_calls = 0
        self.failed = False
        self.initiated = False
        self.tools = {}
        self.last_diagnostic = ""

    def tool_started(self):
        self.tool_calls += 1
        if self.tool_calls > self.tool_limit:
            raise RuntimeError("Tool call limit for this model turn exceeded")

    def answer(self, text):
        if self.size < 24000 and isinstance(text, str) and text:
            text = text[:24000 - self.size]
            self.size += len(text)
            self.parts.append(text)
            self.emit("output", {"text": redact(text)})

    def consume(self, source, line):
        if self.engine == "command":
            self.emit("test_output", {"text": redact(line)})
            return
        if source == "stderr":
            if line.strip():
                self.last_diagnostic = redact(line, 600)
                self.emit("diagnostic", {"text": self.last_diagnostic})
            return
        try:
            event = json.loads(line)
        except ValueError:
            self.emit("unstructured_output", {"text": redact(line)})
            return
        if not isinstance(event, dict):
            return
        kind = event.get("type")
        if kind in ("thread.started", "init"):
            self.initiated = True
            self.session = str(event.get("thread_id") or event.get("session_id") or "")[:100]
            self.emit("session", {"session": self.session, "model": event.get("model", "")})
        elif kind == "message" and event.get("role") == "assistant":
            self.answer(event.get("content"))
        elif kind in ("item.started", "item.completed"):
            item = event.get("item") or {}
            item_type = item.get("type")
            if kind == "item.completed" and item_type == "agent_message":
                self.parts = []
                self.size = 0
                self.answer(item.get("text"))
            if item_type in ("mcp_tool_call", "command_execution", "file_change", "web_search"):
                tool = item.get("tool") or item_type
                if kind == "item.started":
                    self.tool_started()
                self.emit("tool" if kind == "item.started" else "tool_result",
                          {"tool": tool, "result": item.get("status", ""), "exit_code": item.get("exit_code")})
        elif kind in ("tool_use", "tool_result"):
            tool_id = event.get("tool_id")
            if kind == "tool_use":
                self.tool_started()
                self.tools[tool_id] = event.get("tool_name", "")
            tool = event.get("tool_name") or self.tools.get(tool_id, "")
            data = {"tool": tool, "result": event.get("status", "")}
            params = event.get("parameters") or {}
            if tool in ("read_file", "write_file", "replace") and isinstance(params, dict):
                data["path"] = redact(params.get("file_path", ""), 200)
            self.emit("tool" if kind == "tool_use" else "tool_result", data)
        elif kind in ("turn.completed", "result"):
            usage = event.get("usage") or event.get("stats") or {}
            count = usage.get("total_tokens", 0) or (usage.get("input_tokens", 0) + usage.get("output_tokens", 0))
            if usage and isinstance(count, int) and count >= 0:
                self.usage_reported = True
                self.tokens += count
            if event.get("status") == "error":
                self.failed = True
            self.emit("turn_result", {"tokens": self.tokens, "result": event.get("status", "")})
        elif kind in ("error", "turn.failed"):
            detail = event.get("error") or event.get("message", "")
            self.last_diagnostic = redact(detail, 600)
            self.emit("diagnostic", {"text": self.last_diagnostic})
            if kind == "turn.failed":
                self.failed = True


def execute(args, prompt, engine, name, exchange, emit, on_mail, abort, timeout, idle_limit, tool_limit=48):
    reader = EventReader(engine, emit, tool_limit)
    data = queue.Queue(maxsize=256)
    stopping = threading.Event()
    started = time.monotonic()
    process = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, creationflags=HIDDEN)

    def enqueue(item):
        while not stopping.is_set():
            try:
                data.put(item, timeout=0.25)
                return
            except queue.Full:
                continue

    def drain(source, pipe):
        buf = bytearray()
        oversize = False
        max_line = 4 * 1024 * 1024
        with pipe:
            while not stopping.is_set():
                chunk = pipe.readline(65536)
                if not chunk:
                    break
                if oversize:
                    if chunk.endswith(b"\n"):
                        oversize = False
                    continue
                if len(buf) + len(chunk) > max_line:
                    buf.clear()
                    oversize = not chunk.endswith(b"\n")
                    continue
                buf.extend(chunk)
                if chunk.endswith(b"\n"):
                    enqueue((source, buf.decode("utf-8", errors="replace").rstrip()))
                    buf.clear()
            if buf and not oversize and not stopping.is_set():
                enqueue((source, buf.decode("utf-8", errors="replace").rstrip()))
        enqueue((source, None))

    def send_input():
        try:
            with process.stdin:
                process.stdin.write(prompt.encode("utf-8"))
        except OSError:
            pass

    for source in ("stdout", "stderr"):
        threading.Thread(target=drain, args=(source, getattr(process, source)), daemon=True).start()
    threading.Thread(target=send_input, daemon=True).start()
    last_activity = started
    heartbeat = started
    finished_streams = 0
    offset = 0
    delivered = False
    events = 0
    mail_count = 0
    outbox = exchange / "outbox.jsonl"

    def read_mail():
        nonlocal offset, mail_count
        if not outbox.is_file() or mail_count >= 24:
            return
        with outbox.open("rb") as file:
            file.seek(offset)
            while mail_count < 24 and (line := file.readline(16384)):
                if not line.endswith(b"\n"):
                    return
                offset = file.tell()
                try:
                    item = json.loads(line)
                except ValueError:
                    continue
                if isinstance(item, dict):
                    mail_count += 1
                    on_mail(item)

    try:
        while True:
            now = time.monotonic()
            reason = abort()
            if reason:
                raise RuntimeError(reason)
            if now - started > timeout:
                raise RuntimeError("Tool deadline exceeded")
            if idle_limit and now - last_activity > idle_limit:
                raise RuntimeError("Tool idle deadline exceeded")
            if now - heartbeat >= 10:
                emit("heartbeat", {"elapsed": int(now - started), "idle": int(now - last_activity),
                                   "quiet": now - last_activity >= 60})
                heartbeat = now
            read_mail()
            if finished_streams == 2 and process.poll() is not None:
                break
            try:
                source, line = data.get(timeout=0.25)
            except queue.Empty:
                continue
            if line is None:
                finished_streams += 1
                continue
            last_activity = time.monotonic()
            events += 1
            if events > 12000:
                raise RuntimeError("Turn event limit exceeded")
            reader.consume(source, line)
            if reader.initiated and not delivered:
                emit("cli_received", {"session": reader.session})
                delivered = True
        read_mail()
        if process.returncode or reader.failed:
            raise WorkerExit(engine, process.returncode, reader.last_diagnostic)
        return "".join(reader.parts), reader.session
    finally:
        stopping.set()
        if process.poll() is None:
            process.kill()
            process.wait(timeout=10)
            if not stop_container(name):
                emit("cleanup_failed", {"text": f"Could not confirm removal of {name}"})
        if engine != "command" and not reader.usage_reported:
            emit("usage_unavailable", {"text": "The CLI did not report token usage for this turn"})
