"""Stdio MCP tools scoped to the current checkout and turn exchange."""

import json
import heapq
import itertools
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile

EXCHANGE = Path("/exchange")
WORKSPACE = Path("/workspace")
TOOLS = [
    {"name": "open_protocol", "description": "Load the shared AIHub collaboration skill and operating instructions",
     "inputSchema": {"type": "object", "properties": {}}},
    {"name": "receive", "description": "Read and acknowledge the next-turn inbox",
     "inputSchema": {"type": "object", "properties": {}}},
    {"name": "send", "description": "Send an AIHub task message for next-turn delivery",
     "inputSchema": {"type": "object", "properties": {
         "to": {"type": "string"}, "kind": {"enum": ["handoff", "question", "report", "help"]},
         "text": {"type": "string"}}, "required": ["to", "kind", "text"]}},
    {"name": "read_file", "description": "Read a UTF-8 project file relative to /workspace",
     "inputSchema": {"type": "object", "properties": {"path": {"type": "string"},
                     "start_line": {"type": "integer", "minimum": 1},
                     "max_lines": {"type": "integer", "minimum": 1, "maximum": 400}},
                     "required": ["path"]}},
    {"name": "list_directory", "description": "List up to 250 entries in a project directory",
     "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}}},
    {"name": "git_diff", "description": "Read tracked Git changes for a supplied commit or the current checkout",
     "inputSchema": {"type": "object", "properties": {"base": {"type": "string"}}}},
]
if os.environ.get("AIHUB_WORKER_WRITE") == "1":
    TOOLS.append({
        "name": "write_file", "description": "Create or replace a UTF-8 file in this assigned checkout",
        "inputSchema": {"type": "object", "properties": {
            "path": {"type": "string"}, "content": {"type": "string"}},
            "required": ["path", "content"]},
    })
    TOOLS.append({
        "name": "replace_text", "description": "Replace exactly one matching text span in a UTF-8 project file",
        "inputSchema": {"type": "object", "properties": {
            "path": {"type": "string"}, "old": {"type": "string"}, "new": {"type": "string"}},
            "required": ["path", "old", "new"]},
    })


def emit(event):
    with (EXCHANGE / "outbox.jsonl").open("a", encoding="utf-8") as file:
        file.write(json.dumps(event, ensure_ascii=False) + "\n")


def project_path(raw, *, existing, root_allowed=False):
    relative = Path(raw)
    if relative.is_absolute() or any(part.lower() == ".git" or part == ".." for part in relative.parts):
        raise ValueError("Path must be relative to /workspace and outside Git metadata")
    candidate = WORKSPACE / relative
    path = candidate.resolve(strict=existing)
    if not path.is_relative_to(WORKSPACE) or (path == WORKSPACE and not root_allowed) or (
        not existing and any(part.is_symlink() for part in [candidate, *candidate.parents] if part != WORKSPACE)
    ):
        raise ValueError("Path escapes /workspace or uses a symbolic link")
    return path


def write_file(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    mode = stat.S_IMODE(path.stat().st_mode) if path.exists() else 0o644
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as file:
        temp = Path(file.name)
        try:
            file.write(content)
            file.close()
            temp.chmod(mode)
            temp.replace(path)
        finally:
            temp.unlink(missing_ok=True)
    relative = path.relative_to(WORKSPACE).as_posix()
    emit({"write": relative})
    return f"Wrote {relative}"


def call(name, args):
    if name == "open_protocol":
        emit({"skill": "aihub-collaboration"})
        return Path("/opt/aihub/skill/SKILL.md").read_text(encoding="utf-8")
    if name == "receive":
        messages = (EXCHANGE / "inbox.json").read_text(encoding="utf-8")
        emit({"ack": True})
        return "Queued AIHub messages:\n" + messages if messages != "[]" else "No AIHub messages for this turn."
    if name == "send":
        target, kind, text = (args[key] for key in ("to", "kind", "text"))
        if not isinstance(target, str) or not 1 <= len(target) <= 48:
            raise ValueError("Invalid recipient")
        if kind not in {"handoff", "question", "report", "help"} or not isinstance(text, str):
            raise ValueError("Invalid message")
        if not 1 <= len(text.strip()) <= 2000:
            raise ValueError("Message must have 1–2000 characters")
        emit({"to": target, "kind": kind, "text": text})
        return "Received by the turn outbox for next-turn routing."
    if name == "read_file":
        path = project_path(args["path"], existing=True)
        if not path.is_file():
            raise ValueError("Expected a file inside /workspace")
        if "start_line" in args or "max_lines" in args:
            if path.stat().st_size > 4 * 1024 * 1024:
                raise ValueError("File exceeds the 4 MiB range-reading limit")
            start, count = args.get("start_line", 1), args.get("max_lines", 200)
            if not isinstance(start, int) or not 1 <= start <= 100000 or not isinstance(count, int) or not 1 <= count <= 400:
                raise ValueError("Invalid line range")
            with path.open(encoding="utf-8", newline="") as file:
                content = "".join(itertools.islice(file, start - 1, start + count - 1))[:65536]
        else:
            if path.stat().st_size > 65536:
                raise ValueError("Use start_line and max_lines for files larger than 64 KiB")
            content = path.read_bytes().decode("utf-8")
        emit({"read": path.relative_to(WORKSPACE).as_posix()})
        return content
    if name == "list_directory":
        path = project_path(args.get("path", "."), existing=True, root_allowed=True)
        with os.scandir(path) as entries:
            names = heapq.nsmallest(251, (
                entry.name + ("/" if entry.is_dir(follow_symlinks=False) else "")
                for entry in entries if entry.name.lower() != ".git"
            ))
        return "\n".join(names[:250]) + ("\n[listing truncated]" if len(names) > 250 else "")
    if name == "write_file" and os.environ.get("AIHUB_WORKER_WRITE") == "1":
        path = project_path(args["path"], existing=False)
        content = args["content"].encode("utf-8")
        if len(content) > 65536 or (path.exists() and not path.is_file()):
            raise ValueError("Expected a UTF-8 text file no larger than 64 KiB")
        return write_file(path, content)
    if name == "replace_text" and os.environ.get("AIHUB_WORKER_WRITE") == "1":
        path = project_path(args["path"], existing=False)
        old, new = args["old"].encode("utf-8"), args["new"].encode("utf-8")
        if not path.is_file() or path.stat().st_size > 4 * 1024 * 1024 or not old or len(new) > 65536:
            raise ValueError("Expected an existing UTF-8 file and a non-empty search string")
        content = path.read_bytes()
        content.decode("utf-8")
        if content.count(old) != 1:
            raise ValueError("The search text must occur exactly once")
        return write_file(path, content.replace(old, new, 1))
    if name == "git_diff":
        base = args.get("base", "HEAD")
        if not re.fullmatch(r"HEAD|[0-9a-f]{40,64}", base):
            raise ValueError("Git diff needs HEAD or a full commit ID")
        process = subprocess.Popen(
            ["git", "--no-pager", "diff", "--no-ext-diff", "--no-textconv", base, "--"],
            cwd=WORKSPACE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        )
        data = b""
        try:
            with process.stdout:
                data = process.stdout.read(65537)
        finally:
            if process.poll() is None and len(data) > 65536:
                process.kill()
            result = process.wait(timeout=10)
        if result and len(data) <= 65536:
            raise ValueError("Git could not read this baseline")
        return data[:65536].decode("utf-8", errors="replace") + ("\n[diff truncated]" if len(data) > 65536 else "")
    raise ValueError("Unknown tool")


def handle(request):
    method = request.get("method")
    if method == "initialize":
        return {"protocolVersion": request["params"]["protocolVersion"],
                "serverInfo": {"name": "aihub", "version": "1.0.0"},
                "capabilities": {"tools": {}}}
    if method == "tools/list":
        return {"tools": TOOLS}
    if method == "resources/list":
        return {"resources": []}
    if method == "resources/templates/list":
        return {"resourceTemplates": []}
    if method == "tools/call":
        params = request["params"]
        try:
            return {"content": [{"type": "text", "text": call(params["name"], params.get("arguments", {}))}]}
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            return {"isError": True, "content": [{"type": "text", "text": str(error)}]}
    if method == "ping":
        return {}
    return None


for line in sys.stdin:
    try:
        request = json.loads(line)
        if "id" not in request:
            continue
        response = {"jsonrpc": "2.0", "id": request["id"]}
        result = handle(request)
        if result is None:
            response["error"] = {"code": -32601, "message": "Method not found"}
        else:
            response["result"] = result
        print(json.dumps(response, ensure_ascii=False), flush=True)
    except (ValueError, KeyError, TypeError):
        continue
