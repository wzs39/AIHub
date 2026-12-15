import inspect
import os
from pathlib import Path
from unittest.mock import patch
import accounts


def test_parse_usage_text():
    assert accounts._parse_usage_text("New 5h model is 99% faster than before") == []
    assert accounts._parse_usage_text("5-hour limit: 80% used") == [["ChatGPT", "5 小时", 20, ""]]
    assert accounts._parse_usage_text("Weekly limit: 40% remaining") == [["ChatGPT", "每周", 40, ""]]
    assert accounts._parse_usage_text("5 小时剩余 70%") == [["ChatGPT", "5 小时", 70, ""]]
    assert accounts._parse_usage_text("本周已用 35%") == [["ChatGPT", "每周", 65, ""]]
    assert accounts._parse_usage_text(
        "Weekly limit reached: 0% remaining\nUpgrade to save 50% this week"
    ) == [["ChatGPT", "每周", 0, ""]]


def test_codex_watchdog_avoids_run_and_logs_safely(tmp_path=None):
    src = inspect.getsource(accounts.codex)
    assert "run('C:/Windows/System32/taskkill.exe'" not in src
    assert "sp.run(['C:/Windows/System32/taskkill.exe'" in src

    cdp_src = inspect.getsource(accounts.cdp_quota)
    assert "Browser.close" in cdp_src
    assert "SystemRoot" in cdp_src and "taskkill.exe" in cdp_src
    assert "C:/Windows/System32/taskkill.exe" not in cdp_src

    acct_text = Path("accounts.py").read_text(encoding="utf-8")
    assert 'encoding=\'utf-8\'' in acct_text or 'encoding="utf-8"' in acct_text


def test_cdp_quota_security_guards():
    assert accounts._validate_cdp_ws_url("ws://127.0.0.1:9222/devtools/browser/1").startswith("ws://")
    assert accounts._validate_cdp_ws_url("wss://localhost:9222/devtools/browser/1").startswith("wss://")
    for bad in ["ws://evil.example:9222/devtools", "http://127.0.0.1:9222/devtools", ""]:
        try:
            accounts._validate_cdp_ws_url(bad)
            raise AssertionError(f"Expected ValueError for {bad!r}")
        except ValueError:
            pass

    with patch.dict(os.environ, {"LOCALAPPDATA": str(Path.cwd())}), patch.object(
        accounts, "edge_info", return_value=("msedge.exe", ["Default"])
    ):
        assert accounts.cdp_quota("Profile 999") == {"error": "profile"}


if __name__ == "__main__":
    test_parse_usage_text()
    test_codex_watchdog_avoids_run_and_logs_safely()
    test_cdp_quota_security_guards()
    print("PASS accounts audit checks")
