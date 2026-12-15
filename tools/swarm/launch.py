"""Prepare the pinned CLIs inside the worker container."""

import json
import os
from pathlib import Path
import shutil
import sys

HOME = Path(os.environ["HOME"])
SKILL = Path("/opt/aihub/skill")
MCP = "/opt/aihub/protocol.py"


def run(args):
    os.execvp(args[0], args)


def install_skill(folder):
    folder.mkdir(parents=True, exist_ok=True)
    shutil.copytree(SKILL, folder / "aihub-collaboration")


engine, mode, *extra = sys.argv[1:]
HOME.mkdir(parents=True, exist_ok=True)
if engine == "command":
    run(["bash", "-c", extra[0]])

os.environ["AIHUB_WORKER_WRITE"] = "1" if mode == "write" else "0"
os.environ["TERM"] = "xterm-256color"
if engine == "codex":
    home = Path("/profile")
    os.environ["CODEX_HOME"] = str(home)
    install_skill(HOME / ".agents" / "skills")
    common = [
        "-c", 'mcp_servers.aihub.command="python3"',
        "-c", f'mcp_servers.aihub.args=["{MCP}"]',
        "-c", 'mcp_servers.aihub.env_vars=["AIHUB_WORKER_WRITE", "GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0", "GIT_CONFIG_VALUE_0"]',
        "-c", 'mcp_servers.aihub.startup_timeout_sec=15',
        "-c", 'mcp_servers.aihub.default_tools_approval_mode="approve"',
        "-c", 'approval_policy="never"',
        "-c", 'shell_environment_policy.inherit="none"',
    ]
    if mode == "version":
        run(["codex", "--version"])
    args = ["codex", *common, "exec", "--trust", "--sandbox",
            "workspace-write" if mode == "write" else "read-only"]
    if extra and extra[0]:
        args += ["resume", "--all", "--json", "--skip-git-repo-check", "--", extra[0], "-"]
    else:
        args += ["--json", "--skip-git-repo-check", "-"]
    run(args)

if engine == "gemini":
    gemini_home = HOME / ".gemini"
    install_skill(gemini_home / "skills")
    (gemini_home / "tmp").symlink_to("/profile/tmp", target_is_directory=True)
    Path("/profile/tmp").mkdir(exist_ok=True)
    credentials = Path("/profile/oauth_creds.json")
    if credentials.exists():
        (gemini_home / credentials.name).symlink_to(credentials)
    auth = "vertex-ai" if os.environ.get("GOOGLE_GENAI_USE_VERTEXAI", "").lower() == "true" else (
        "gemini-api-key" if os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY") else "oauth-personal")
    settings = {
        "security": {"auth": {"selectedType": auth}},
        "mcpServers": {"aihub": {"command": "python3", "args": [MCP], "trust": True}},
        "general": {"enableAutoUpdate": False, "enableAutoUpdateNotification": False},
    }
    (gemini_home / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
    if mode == "version":
        run(["gemini", "--version"])
    args = ["gemini", "--skip-trust", "--allowed-mcp-server-names", "aihub",
            "--include-directories", str(gemini_home / "skills"),
            "--output-format", "stream-json", "--approval-mode", "auto_edit", "-p", ""]
    if os.environ.get("AIHUB_GEMINI_MODEL"):
        args += ["--model", os.environ["AIHUB_GEMINI_MODEL"]]
    if extra and extra[0]:
        args += ["--resume", extra[0]]
    run(args)

raise SystemExit("Unknown worker engine")
