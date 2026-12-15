from pathlib import Path
import re
from playwright.sync_api import sync_playwright

with sync_playwright() as pw:
    browser = pw.chromium.launch(
        executable_path=str(
            next(
                (Path.home() / "AppData/Local/ms-playwright").glob(
                    "chromium-*/chrome-win64/chrome.exe"
                ),
                pw.chromium.executable_path,
            )
        )
    )
    page = browser.new_page(viewport=dict(width=970, height=805))
    page.set_default_timeout(4000)
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))

    html = Path("ui/index.html").read_text(encoding="utf-8")
    page.set_content(
        re.sub(
            r"<script.*?</script>|<meta[^>]+Content-Security[^>]+>",
            "",
            html,
            flags=re.S,
        )
    )
    for css in ["cards", "desk", "compact", "collab"]:
        page.add_style_tag(
            content=Path(f"ui/{css}.css").read_text(encoding="utf-8")
        )

    page.evaluate(
        """
        window.files = {};
        window.calls = [];
        window.patches = [];
        window.merges = [];
        window.reverts = [];
        window.pendingRuns = new Map();
        window.listeners = new Map();
        window.dialogPrompts = [];
        window.delayNext = false;
        window.envChecks = [];
        window.emitTauriEvent = (name, payload) => {
            const list = window.listeners.get(name) || [];
            for (const fn of list) fn({ payload });
        };
        window.emitProgress = (payload) => window.emitTauriEvent('ai-progress', payload);
        window.resolvePending = (id, reply) => {
            const entry = window.pendingRuns.get(id);
            if (!entry) throw new Error('missing pending run for ' + id);
            window.pendingRuns.delete(id);
            entry.resolve(reply);
        };
        window.__TAURI__ = {
            event: {
                listen: async (name, cb) => {
                    const arr = window.listeners.get(name) || [];
                    arr.push(cb);
                    window.listeners.set(name, arr);
                    return () => {};
                }
            },
            core: {
                invoke: async (cmd, o = {}) => {
                    if (cmd === 'choose_project') return 'demo';
                    if (cmd === 'running_ai') {
                        window.runningAiCalls = (window.runningAiCalls || 0) + 1;
                        return window.mockRunningAi || [];
                    }
                    if (cmd === 'ag_models') return 'Example Model';
                    if (cmd === 'env_check') {
                        window.envChecks.push(o);
                        if (window.mockEnvCheck) return window.mockEnvCheck(o);
                        return {
                            overall: 'green',
                            slot: o.slot || 'agy:1',
                            proxyActive: false,
                            proxySummary: '直连',
                            durationMs: 85,
                            items: [
                                { id: 'docker_engine', label: 'Docker Desktop Linux 引擎', status: 'green', statusText: '正常', summary: 'Linux 引擎运行中', detail: 'Server.Os = linux', hint: '', durationMs: 20 },
                                { id: 'docker_image', label: '镜像版本 (aihub-agy:017)', status: 'green', statusText: '正常', summary: '已就绪 (aihub-agy:017)', detail: 'ID abcdef123456', hint: '', durationMs: 18 },
                                { id: 'slot_auth', label: '所选槽位登录态', status: 'green', statusText: '正常', summary: (o.slot || 'agy:1') + ' 已登录', detail: 'Signed in as dev@example.com', hint: '', durationMs: 42 },
                                { id: 'ag_models', label: 'agy models 连通性', status: 'green', statusText: '正常', summary: '连通正常 · 1 个可用模型', detail: '可用示例：check-slot-model', hint: '', models: 'check-slot-model\\tCheck Slot Model', modelsCount: 1, durationMs: 85 },
                                { id: 'workspace_mount', label: '工作区挂载权限', status: 'green', statusText: '正常', summary: '挂载权限正常', detail: 'C:\\\\demo', hint: '', durationMs: 35 }
                            ]
                        };
                    }
                    if (cmd === 'available_ai') {
                        return { codex: true, agyLocal: true, agySlots: [1, 2], ollama: ['test'] };
                    }
                    if (cmd === 'ai_directory') {
                        if (window.isolatedIds?.has(o.id)) return 'worktree-' + o.id;
                        return 'demo';
                    }
                    if (cmd === 'pick_task_files') return ['src/shared.rs'];
                    if (cmd === 'task_tree') return 'worktree-' + o.id;
                    if (cmd === 'task_snapshot') {
                        return { isGit: true, head: '1'.repeat(40), stash: '', untracked: [], directory: 'demo' };
                    }
                    if (cmd === 'task_diff') {
                        return {
                            isGit: true,
                            directory: 'worktree-' + o.id,
                            isolated: true,
                            branch: 'aihub/task-' + o.id,
                            head: 'abc1234',
                            dirty: true,
                            changed: ['src/shared.rs', 'rogue.txt'],
                            outOfScope: ['rogue.txt'],
                            stat: ' 2 files changed, 3 insertions(+), 1 deletion(-)',
                            diff: 'diff --git a/src/shared.rs b/src/shared.rs\\n--- a/src/shared.rs\\n+++ b/src/shared.rs\\n@@ -1,2 +1,3 @@\\n fn keep_context_unchanged_with_a_very_long_identifier_for_wrapping_check() {}\\n-old line\\n+new ok line\\n+second ok',
                            truncated: false,
                            compareRef: '1'.repeat(40)
                        };
                    }
                    if (cmd === 'task_revert') {
                        window.reverts.push(o);
                        return '已回滚到本轮执行前快照';
                    }
                    if (cmd === 'task_merge') {
                        window.merges.push(o);
                        return { ok: true, stage: 'merged', commit: 'deadbee', cleaned: true, verifyOutput: '1 passed' };
                    }
                    if (cmd === 'task_remove_tree') return '已清理独立工作区';
                    if (cmd === 'patch_board_card') {
                        window.patches.push(o.card);
                        const cur = window.files['board.json']
                            ? JSON.parse(window.files['board.json'])
                            : { cards: [], edges: [] };
                        const idx = cur.cards.findIndex(c => c.id === o.card.id);
                        if (idx >= 0) cur.cards[idx] = o.card;
                        else cur.cards.push(o.card);
                        const raw = JSON.stringify(cur, null, 2);
                        window.files['board.json'] = raw;
                        return raw;
                    }
                    if (cmd === 'project_file') {
                        if (o.content === undefined) return window.files[o.name] || '';
                        window.files[o.name] = o.content;
                        return o.content;
                    }
                    if (cmd === 'run_ai') {
                        window.calls.push(o);
                        if(window.testTeam && window.calls.length===1)
                            return JSON.stringify({tasks:[
                              {title:'开发',body:'处理搜索',owner:'codex'},
                              {title:'检查',body:'验收',owner:'agy:8'}
                            ]})
                        if(window.testTeam && window.calls.length===2) window.manualRuns=new Set([o.id])

                        if (window.manualRuns?.has(o.id)) {
                            return new Promise((resolve, reject) => {
                                window.pendingRuns.set(o.id, { resolve, reject, args: o });
                            });
                        }
                        return 'sync reply for ' + o.model;
                    }
                    if (cmd === 'stop_ai') return null;
                    return '';
                }
            }
        };
        """
    )

    page.add_script_tag(
        content=Path("ui/collab.js").read_text(encoding="utf-8"), type="module"
    )
    page.wait_for_selector("#hubSpace", state="attached")

    dialog_texts = []
    reject_next_dialog = {"value": False}

    def handle_dialog(d):
        dialog_texts.append(d.message)
        if reject_next_dialog["value"]:
            reject_next_dialog["value"] = False
            d.dismiss()
        else:
            d.accept()

    page.on("dialog", handle_dialog)
    click = lambda sid: page.click("#hub_" + sid)

    page.click("#collabOpen")
    assert page.evaluate("document.querySelector('#hubSpace').open") is True

    # Create 4 tasks via batch: Task A, Task B, Task D, Task E
    click("quick")
    page.fill("#hub_list", "@Codex Task A｜实现 A\n@AG01 Task B｜实现 B\n@Codex Task D｜共享 D\n@AG02 Task E｜共享 E")
    click("createBatch")

    cards_json = page.evaluate("JSON.parse(window.files['board.json']).cards")
    ids = {c["title"]: c["id"] for c in cards_json}
    assert len(ids) == 4

    # 1. Test concurrent execution + non-blocking navigation + ai-progress session capture
    page.evaluate(f"window.manualRuns = new Set([{ids['Task A']!r}, {ids['Task B']!r}, {ids['Task D']!r}]);")
    click("kanban")
    page.locator(".job").filter(has_text="Task A").locator(".assign").click()
    page.check("#hub_allowWrite")
    click("sendAI")

    # Non-blocking check: back button and kanban button remain enabled while Task A runs
    assert page.is_visible("#hub_stopAI")
    assert not page.is_disabled("#hub_backAI")
    assert not page.is_disabled("#hub_kanban")
    page.evaluate(
        f"window.emitProgress({{id: {ids['Task A']!r}, phase: 'session', sessionId: 'session_A_01'}});"
        f"window.emitProgress({{id: {ids['Task A']!r}, phase: 'tool', detail: '调用工具 write_file', log: '[调用工具] write_file: src/a.rs'}});"
        f"window.emitProgress({{id: {ids['Task A']!r}, phase: 'tool_done', detail: '完成工具 write_file', log: '[工具完成] write_file'}});"
        f"window.emitProgress({{id: {ids['Task A']!r}, phase: 'thinking', detail: '思考中', delta: 'checking ownership'}});"
        f"window.emitProgress({{id: {ids['Task A']!r}, phase: 'stderr', detail: 'stderr line', log: '[stderr] info notice'}});"
        f"window.emitProgress({{id: {ids['Task A']!r}, phase: 'reply', detail: '生成答复中（5 字）', delta: '流式'}});"
        f"window.emitProgress({{id: {ids['Task A']!r}, phase: 'reply', detail: '生成答复中（7 字）', delta: '输出中'}});"
    )
    assert "后台 1 项" in page.inner_text("#hub_runQueue")
    assert page.is_visible("#hub_liveBox")
    live_text = page.inner_text("#hub_liveLog")
    assert "src/a.rs" in live_text and "checking ownership" in live_text and "info notice" in live_text, live_text
    assert page.is_visible("#hub_aiReply") and page.input_value("#hub_aiReply") == "流式输出中"

    click("kanban")
    assert page.locator(".job").filter(has_text="Task A").locator("[data-run-badge]").is_visible()

    # Launch Task B concurrently while Task A is still running
    page.locator(".job").filter(has_text="Task B").locator(".assign").click()
    assert page.is_hidden("#hub_stopAI")
    assert not page.is_disabled("#hub_sendAI")
    click("sendAI")
    page.evaluate(
        f"window.emitProgress({{id: {ids['Task B']!r}, phase: 'session', sessionId: 'session_B_01'}});"
    )
    assert "后台 2 项" in page.inner_text("#hub_runQueue")

    click("kanban")
    # Resolve Task B first, then Task A, verify both persist atomically without losing either
    page.evaluate(f"window.resolvePending({ids['Task B']!r}, 'Task B done');")
    page.wait_for_function("document.querySelector('#hub_runQueue').textContent.includes('1 项')")
    page.evaluate(f"window.resolvePending({ids['Task A']!r}, 'Task A done');")
    page.wait_for_function("document.querySelector('#hub_runQueue').hidden === true")

    board_after = page.evaluate("JSON.parse(window.files['board.json'])")
    by_title = {c["title"]: c for c in board_after["cards"]}
    assert by_title["Task A"]["state"] == 2 and "Task A done" in by_title["Task A"]["result"]
    assert by_title["Task B"]["state"] == 2 and "Task B done" in by_title["Task B"]["result"]
    assert by_title["Task A"]["lastSessionId"] == "session_A_01"
    assert by_title["Task B"]["lastSessionId"] == "session_B_01"

    # 2. Test DAG cycle rejection, blocked badge, and unlock notice
    click("board")
    node_a = page.locator(f"#hubWorld button[data-node-id='{ids['Task A']}']")
    node_d = page.locator(f"#hubWorld button[data-node-id='{ids['Task D']}']")
    node_a.click()
    click("link")
    node_d.click()
    assert page.locator("#hubWorld path").count() == 1

    # Reverse edge D -> A creates cycle A -> D -> A: must be rejected
    node_d.click()
    click("link")
    node_a.click()
    assert page.locator("#hubWorld path").count() == 1
    assert "循环依赖" in page.inner_text("#hub_message")

    click("kanban")
    job_d = page.locator(".job").filter(has_text="Task D")
    assert "等上游" in job_d.inner_text()

    # Drag Task A to 已完成 (lane 3) -> Task D unlocks cleanly
    lanes = page.locator("#hub_lanes > div")
    page.locator(".job").filter(has_text="Task A").locator("button[draggable=true]").drag_to(lanes.nth(3))
    page.wait_for_function("!document.querySelector('.job .badge.block')")
    assert "解锁" in page.inner_text("#hub_message")

    # 3. File footprint conflict warning when unisolated concurrent write tasks overlap
    for title in ["Task D", "Task E"]:
        page.locator(".job").filter(has_text=title).locator("button[draggable=true]").click()
        click("pickFiles")
        page.wait_for_selector("#hub_taskFiles button")
        click("apply")
        page.wait_for_selector("#hub_lanes")
    page.locator(".job").filter(has_text="Task D").locator(".assign").click()
    page.check("#hub_allowWrite")
    click("sendAI")
    page.wait_for_function(f"window.pendingRuns.has({ids['Task D']!r})")
    click("kanban")

    page.locator(".job").filter(has_text="Task E").locator(".assign").click()
    page.check("#hub_allowWrite")
    reject_next_dialog["value"] = True
    click("sendAI")
    page.wait_for_timeout(150)
    assert any("也关联了" in t and "src/shared.rs" in t for t in dialog_texts), dialog_texts
    # Because user declined overlap warning, Task E did not start
    assert page.evaluate(f"window.pendingRuns.has({ids['Task E']!r})") is False
    page.evaluate(f"window.resolvePending({ids['Task D']!r}, 'Task D done');")
    page.wait_for_function("document.querySelector('#hub_runQueue').hidden === true")

    # 4. Diff review drawer, out-of-scope warning, feedback resume, relay diff injection, revert & merge
    page.evaluate("window.manualRuns.clear();")
    click("kanban")
    page.locator(".job").filter(has_text="Task A").locator(".diffQuick").click()
    assert page.is_visible("#hub_diffPanel")
    assert "rogue.txt" in page.inner_text("#hub_scopeWarn")
    assert page.locator("#hub_diffView .diffLine.add").count() >= 2
    assert page.locator("#hub_diffView .diffLine.del").count() == 1
    assert page.locator("#hub_diffView .diffLine.hunk").count() == 1

    # Verify diff line numbers on context, del, and add lines
    diff_nums = page.locator("#hub_diffView .diffNum").all_inner_texts()
    assert len(diff_nums) == 4, diff_nums
    assert "1" in diff_nums[0]
    assert "2" in diff_nums[1]
    assert "2" in diff_nums[2]
    assert "3" in diff_nums[3]

    # Verify attempts list renders cleanly and shows attempt details
    assert page.is_visible("#hub_attemptList")
    assert "执行记录" in page.inner_text("#hub_attemptSummary")
    page.eval_on_selector("#hub_attemptList", "el => el.open = true")
    assert page.locator("#hub_attemptItems .attemptRow").count() >= 1
    attempt_text = page.inner_text("#hub_attemptItems")
    assert "codex" in attempt_text and "changed 2" in attempt_text and "oob(1)" in attempt_text

    # Send review feedback -> uses resume session_A_01
    page.fill("#hub_reviewNote", "请删除 rogue.txt 仅改 shared.rs")
    click("sendFeedback")
    page.wait_for_function("window.calls.at(-1)?.resume === 'session_A_01'")
    last_call = page.evaluate("window.calls.at(-1)")
    assert last_call["write"] is True
    assert "请删除 rogue.txt" in last_call["prompt"]

    # Check AI view resume checkbox & diff-aware relay review
    page.locator(".job").filter(has_text="Task A").locator(".assign").click()
    assert page.is_visible("#hub_resumeWrap")
    page.check("#hub_resumeSession")
    page.select_option("#hub_relay", "ollama:test")
    click("sendAI")
    r1 = page.evaluate("window.calls.at(-2)")
    r2 = page.evaluate("window.calls.at(-1)")
    assert r1["resume"] == "session_A_01"
    assert r2["model"] == "ollama:test" and "rogue.txt" in r2["prompt"] and "+new ok line" in r2["prompt"]

    # Revert and Merge in Diff review panel
    click("diffBtn")
    click("revertBtn")
    assert page.evaluate("window.reverts.length === 1")
    page.fill("#hub_verifyCmd", "pytest")
    click("mergeBtn")
    merge_call = page.evaluate("window.merges.at(-1)")
    assert merge_call["verifyCmd"] == "pytest" and merge_call["cleanup"] is True
    assert any("> pytest" in t for t in dialog_texts), dialog_texts
    assert "deadbee" in page.inner_text("#hub_reviewOutput")

    # 4b. Relay round-2 must preserve round-1 lastEngine & lastSessionId + isolate agy slot families
    page.evaluate(f"window.manualRuns = new Set([{ids['Task B']!r}]);")
    click("kanban")
    page.locator(".job").filter(has_text="Task B").locator(".assign").click()
    page.select_option("#hub_engine", "codex")
    page.check("#hub_allowWrite")
    page.select_option("#hub_relay", "agy:1")
    click("sendAI")
    page.wait_for_function(f"window.pendingRuns.has({ids['Task B']!r})")
    page.evaluate(
        f"window.emitProgress({{id: {ids['Task B']!r}, phase: 'session', sessionId: 'r1_sess_keep'}});"
        f"window.resolvePending({ids['Task B']!r}, 'Round 1 answer');"
    )
    page.wait_for_function(
        f"window.calls.at(-1)?.model === 'agy:1' && window.pendingRuns.has({ids['Task B']!r})"
    )
    page.evaluate(
        f"window.emitProgress({{id: {ids['Task B']!r}, phase: 'session', sessionId: 'r2_sess_should_ignore'}});"
        f"window.resolvePending({ids['Task B']!r}, 'Round 2 review');"
    )
    page.wait_for_function("document.querySelector('#hub_runQueue').hidden === true")
    board_relay = page.evaluate("JSON.parse(window.files['board.json'])")
    task_b = next(c for c in board_relay["cards"] if c["id"] == ids["Task B"])
    assert task_b["lastEngine"] == "codex", task_b
    assert task_b["lastReviewEngine"] == "agy:1", task_b
    assert task_b["lastSessionId"] == "r1_sess_keep", task_b
    assert task_b["attempts"][-1]["sessionId"] == "r1_sess_keep", task_b

    # Verify engineFamily isolation across agy slots (agy:1 vs agy:2 must not share session resume)
    page.evaluate("window.manualRuns.clear();")
    click("kanban")
    page.locator(".job").filter(has_text="Task E").locator(".assign").click()
    page.select_option("#hub_engine", "agy:1")
    page.evaluate(f"window.manualRuns = new Set([{ids['Task E']!r}]);")
    click("sendAI")
    page.wait_for_function(f"window.pendingRuns.has({ids['Task E']!r})")
    page.evaluate(
        f"window.emitProgress({{id: {ids['Task E']!r}, phase: 'session', sessionId: 'agy1_sess_99'}});"
        f"window.resolvePending({ids['Task E']!r}, 'AG01 reply');"
    )
    page.wait_for_function("document.querySelector('#hub_runQueue').hidden === true")
    page.evaluate("window.manualRuns.clear();")
    click("kanban")
    page.locator(".job").filter(has_text="Task E").locator(".assign").click()
    page.select_option("#hub_engine", "agy:1")
    assert page.is_visible("#hub_resumeWrap")
    page.select_option("#hub_engine", "agy:2")
    assert page.is_hidden("#hub_resumeWrap")
    click("backAI")

    # 4c. Background AI run followed by undo and form.apply preserves result/lastSessionId/attempts
    click("quick")
    page.fill("#hub_list", "@Codex Task BG1｜背景撤销测试\n@Codex Task BG2｜表单合并测试")
    click("createBatch")
    cards_bg = page.evaluate("JSON.parse(window.files['board.json']).cards")
    ids.update({c["title"]: c["id"] for c in cards_bg})

    # Part 1: Background AI completes, then undo reverts an earlier UI drag without losing BG1 AI output
    page.evaluate(f"window.manualRuns = new Set([{ids['Task BG1']!r}, {ids['Task BG2']!r}]);")
    click("kanban")
    page.locator(".job").filter(has_text="Task BG1").locator(".assign").click()
    click("sendAI")
    page.wait_for_function(f"window.pendingRuns.has({ids['Task BG1']!r})")
    page.evaluate(f"window.emitProgress({{id: {ids['Task BG1']!r}, phase: 'session', sessionId: 'bg1_sess_01'}});")

    click("board")
    pre_drag_x = page.evaluate(
        f"JSON.parse(window.files['board.json']).cards.find(c => c.id === {ids['Task D']!r}).x"
    )
    node_d_box = page.locator(f"#hubWorld button[data-node-id='{ids['Task D']}']").bounding_box()
    page.mouse.move(node_d_box["x"] + 50, node_d_box["y"] + 50)
    page.mouse.down()
    page.mouse.move(node_d_box["x"] + 170, node_d_box["y"] + 60, steps=6)
    page.mouse.up()
    page.wait_for_function(
        f"JSON.parse(window.files['board.json']).cards.find(c => c.id === {ids['Task D']!r}).x !== {pre_drag_x}"
    )

    page.evaluate(f"window.resolvePending({ids['Task BG1']!r}, 'BG1 background output');")
    page.wait_for_function("document.querySelector('#hub_runQueue').hidden === true")

    click("undo")
    page.wait_for_function(
        f"Math.abs(JSON.parse(window.files['board.json']).cards.find(c => c.id === {ids['Task D']!r}).x - {pre_drag_x}) < 0.01"
    )
    bg1_after_undo = page.evaluate(
        f"JSON.parse(window.files['board.json']).cards.find(c => c.id === {ids['Task BG1']!r})"
    )
    assert "BG1 background output" in bg1_after_undo["result"], bg1_after_undo
    assert bg1_after_undo["lastSessionId"] == "bg1_sess_01", bg1_after_undo
    assert len(bg1_after_undo["attempts"]) == 1, bg1_after_undo
    assert bg1_after_undo["state"] == 2, bg1_after_undo

    # Part 2: Background AI completes while form is open, then form.apply preserves background AI output
    click("kanban")
    page.locator(".job").filter(has_text="Task BG2").locator(".assign").click()
    click("sendAI")
    page.wait_for_function(f"window.pendingRuns.has({ids['Task BG2']!r})")
    page.evaluate(f"window.emitProgress({{id: {ids['Task BG2']!r}, phase: 'session', sessionId: 'bg2_sess_01'}});")
    click("kanban")
    page.locator(".job").filter(has_text="Task BG2").locator("button[draggable=true]").click()
    page.fill("#hub_body", "用户同时修改了任务说明")
    page.evaluate(f"window.resolvePending({ids['Task BG2']!r}, 'BG2 background output');")
    page.wait_for_function("document.querySelector('#hub_runQueue').hidden === true")
    click("apply")
    page.wait_for_selector("#hub_lanes")
    bg2_after_apply = page.evaluate(
        f"JSON.parse(window.files['board.json']).cards.find(c => c.id === {ids['Task BG2']!r})"
    )
    assert bg2_after_apply["body"] == "用户同时修改了任务说明", bg2_after_apply
    assert "BG2 background output" in bg2_after_apply["result"], bg2_after_apply
    assert bg2_after_apply["lastSessionId"] == "bg2_sess_01", bg2_after_apply
    assert len(bg2_after_apply["attempts"]) == 1, bg2_after_apply
    assert bg2_after_apply["state"] == 2, bg2_after_apply
    page.evaluate("window.manualRuns.clear();")

    # 5. Responsive layout overflow check + .night dark-mode contrast check across ALL views
    def verify_night_contrast(selector):
        colors = page.evaluate(
            """sel => {
                const el = document.querySelector(sel);
                const cs = getComputedStyle(el);
                const parseRgb = s => {
                    const m = s.match(/rgba?\\((\\d+),\\s*(\\d+),\\s*(\\d+)/);
                    return m ? [Number(m[1]), Number(m[2]), Number(m[3])] : null;
                };
                const lum = ([r, g, b]) => {
                    const ch = [r, g, b].map(v => {
                        const x = v / 255;
                        return x <= 0.03928 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4);
                    });
                    return 0.2126 * ch[0] + 0.7152 * ch[1] + 0.0722 * ch[2];
                };
                const fg = parseRgb(cs.color);
                const bg = parseRgb(cs.backgroundColor);
                const l1 = Math.max(lum(fg), lum(bg));
                const l2 = Math.min(lum(fg), lum(bg));
                return { fg, bg, fgLum: lum(fg), bgLum: lum(bg), ratio: (l1 + 0.05) / (l2 + 0.05) };
            }""",
            selector,
        )
        assert colors["bgLum"] < 0.1, (selector, colors)
        assert colors["fgLum"] > 0.45, (selector, colors)
        assert colors["ratio"] >= 4.5, (selector, colors)

    for width in [750, 970]:
        page.set_viewport_size(dict(width=width, height=590))
        for tab in ["board", "kanban", "pass", "memory", "quick"]:
            click(tab)
            assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hubSpace").element_handle()), (width, tab)
        click("kanban")
        page.locator(".job").filter(has_text="Task A").locator("button[draggable=true]").click()
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hubSpace").element_handle()), (width, "form")
        click("diffBtn")
        page.eval_on_selector("#hub_attemptList", "el => el.open = true")
        click("revertBtn")
        assert page.is_visible("#hub_reviewOutput")
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hubSpace").element_handle()), (width, "review")
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hub_diffView").element_handle()), (width, "diffView")
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hub_attemptList").element_handle()), (width, "attemptList")

        page.evaluate("document.body.classList.add('night')")
        for sel in ["#hub_diffView", "#hub_diffStat", "#hub_reviewOutput"]:
            verify_night_contrast(sel)
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hubSpace").element_handle()), (width, "review-night")
        page.evaluate("document.body.classList.remove('night')")

        click("openFormFromReview")
        click("ask")
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hubSpace").element_handle()), (width, "ai")
        click("backAI")

    # 6. syncRunningFromBackend auto-clears recovered runs via running_ai polling
    click("exit")
    page.evaluate(f"window.mockRunningAi = [{ids['Task A']!r}]; window.runningAiCalls = 0;")
    page.click("#collabOpen")
    page.wait_for_function("document.querySelector('#hub_runQueue').hidden === false && document.querySelector('#hub_runQueue').textContent.includes('后台 1 项')")
    assert page.locator(f"#hubWorld button[data-node-id='{ids['Task A']}'].runningNode").count() == 1
    page.evaluate("window.mockRunningAi = [];")
    page.wait_for_function(
        "document.querySelector('#hub_runQueue').hidden === true && window.runningAiCalls >= 2",
        timeout=6000,
    )
    assert page.locator(f"#hubWorld button[data-node-id='{ids['Task A']}'].runningNode").count() == 0

    # 7. Whiteboard quick AI button (#hub_canvasRun) + liveBox responsive & .night contrast
    page.evaluate(f"window.manualRuns = new Set([{ids['Task A']!r}]);")
    click("board")
    node_a_final = page.locator(f"#hubWorld button[data-node-id='{ids['Task A']}']")
    node_a_final.click()
    assert not page.is_disabled("#hub_canvasRun")
    click("canvasRun")
    assert page.is_visible("#hub_ai")
    click("sendAI")
    page.wait_for_function(f"window.pendingRuns.has({ids['Task A']!r})")
    page.evaluate(
        f"window.emitProgress({{id: {ids['Task A']!r}, phase: 'tool', detail: '执行命令中', log: '$ cargo test'}});"
        f"window.emitProgress({{id: {ids['Task A']!r}, phase: 'reply', detail: '生成答复中', delta: 'live delta'}});"
    )
    click("board")
    assert page.inner_text("#hub_canvasRun") == "查看运行"
    click("canvasRun")
    assert page.is_visible("#hub_liveBox")
    assert "$ cargo test" in page.inner_text("#hub_liveLog")
    assert page.input_value("#hub_aiReply") == "live delta"
    page.evaluate("document.body.classList.add('night')")
    for sel in ["#hub_liveBox", "#hub_liveLog"]:
        verify_night_contrast(sel)
    for w in [750, 970]:
        page.set_viewport_size(dict(width=w, height=590))
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hubSpace").element_handle()), (w, "live-ai-night")
    page.evaluate("document.body.classList.remove('night')")
    page.evaluate(f"window.resolvePending({ids['Task A']!r}, 'Done via canvasRun');")
    page.wait_for_function("document.querySelector('#hub_runQueue').hidden === true")

    # 8. Whiteboard controls: auto-layout, zoom bar, clickable edge + Delete/Ctrl+Z, Ctrl+D clone + Arrow nudge + Delete
    click("board")
    click("autoLayout")
    laid_cards = page.evaluate("JSON.parse(window.files['board.json']).cards")
    card_a_laid = next(c for c in laid_cards if c["id"] == ids["Task A"])
    card_d_laid = next(c for c in laid_cards if c["id"] == ids["Task D"])
    assert card_a_laid["x"] < card_d_laid["x"], (card_a_laid, card_d_laid)

    # Floating zoom bar controls (not inside #hubWorld)
    assert page.locator("#hubWorld #hub_zoomBar").count() == 0
    click("zoomReset")
    assert page.inner_text("#hub_zoomReset") == "100%"
    click("zoomIn")
    assert page.inner_text("#hub_zoomReset") != "100%"
    click("zoomReset")
    assert page.inner_text("#hub_zoomReset") == "100%"

    # Click real midpoint on SVG Bezier path (pointer-events: stroke) -> selects edge -> Delete removes -> Ctrl+Z restores
    assert page.locator("#hubWorld path").count() == 1
    pt = page.evaluate(
        """() => {
            const p = document.querySelector('#hubWorld svg path');
            const mid = p.getPointAtLength(p.getTotalLength() / 2);
            const ctm = p.getScreenCTM();
            const pt = p.ownerSVGElement.createSVGPoint();
            pt.x = mid.x; pt.y = mid.y;
            const s = pt.matrixTransform(ctm);
            return { x: s.x, y: s.y };
        }"""
    )
    page.mouse.click(pt["x"], pt["y"])
    assert page.locator("#hubWorld path.edgeSelected").count() == 1
    assert page.inner_text("#hub_canvasDel") == "删连线"
    page.keyboard.press("Delete")
    page.wait_for_function("document.querySelectorAll('#hubWorld path').length === 0")
    page.keyboard.press("Control+z")
    page.wait_for_function("document.querySelectorAll('#hubWorld path').length === 1")

    # Select Task A -> Ctrl+D clone -> ArrowRight nudge -> Delete clone -> count back to original
    before_count = page.locator("#hubWorld button").count()
    page.locator(f"#hubWorld button[data-node-id='{ids['Task A']}']").click()
    assert not page.is_disabled("#hub_canvasDiff")
    assert not page.is_disabled("#hub_canvasDup")
    assert not page.is_disabled("#hub_canvasDel")
    page.keyboard.press("Control+d")
    page.wait_for_function(f"document.querySelectorAll('#hubWorld button').length === {before_count + 1}")
    clone_before_x = page.evaluate("JSON.parse(window.files['board.json']).cards.at(-1).x")
    page.keyboard.press("ArrowRight")
    page.wait_for_function(
        f"JSON.parse(window.files['board.json']).cards.at(-1).x === {clone_before_x + 12}"
    )
    page.keyboard.press("Delete")
    page.wait_for_function(f"document.querySelectorAll('#hubWorld button').length === {before_count}")

    # Night & responsive layout check on upgraded whiteboard toolbar + zoom bar
    for w in [750, 970]:
        page.set_viewport_size(dict(width=w, height=590))
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hubSpace").element_handle()), (w, "board-light")
        page.evaluate("document.body.classList.add('night')")
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hubSpace").element_handle()), (w, "board-night")
        page.evaluate("document.body.classList.remove('night')")

    click("quick")
    page.fill("#hub_list","测试模型设置")
    click("split")
    page.select_option("#hub_planner","agy:2")
    click("agConfig")
    assert page.input_value("#hub_agSlot")=="agy:2"
    click("agLoad")
    page.locator("#hub_agChoices button").first.click()
    page.select_option("#hub_agPower","high")
    page.check("#hub_agOnline")
    click("agDone")
    click("plan")
    page.wait_for_function("calls.at(-1).agModel==='Example Model'")
    assert page.evaluate("calls.at(-1).agEffort==='high' && calls.at(-1).agOnline && !calls.at(-1).write")
    click("backList")
    click("mission")
    page.fill("#hub_goal", "修复搜索")
    page.check('#hub_members input[value="agy:1"]')
    click("teamPick")
    page.evaluate("window.calls=[];window.testTeam=true")
    click("launch")
    page.wait_for_function("calls.length===2")
    click("hold")
    page.fill("#hub_instruction","检查中文")
    click("inject")
    page.evaluate("resolvePending(calls[1].id,'已处理')")
    page.wait_for_function("hub_teamState.textContent==='已暂停'")
    assert page.evaluate("calls.length===2")
    click("hold")
    page.wait_for_function("hub_teamState.textContent.includes('等待审核')")
    calls=page.evaluate("window.calls")
    assert len(calls)==3 and calls[2]['model']=='agy:1'
    assert '已处理' in calls[2]['prompt'] and '检查中文' in calls[2]['prompt']
    assert all(not c['write'] and c['files']==['src/shared.rs'] for c in calls)
    page.evaluate("window.calls=[]")
    click("replan")
    click("launch")
    page.wait_for_function("calls.length===2")
    click("halt")
    page.evaluate("resolvePending(calls[1].id,'late result')")
    page.wait_for_function("hub_teamState.textContent==='已停止'")
    assert page.evaluate("calls.length===2")

    # 9. One-click preflight self-check traffic lights + login warmup cache sync
    page.evaluate(
        """() => {
            window.envChecks = [];
            window.mockEnvCheck = (o) => ({
                overall: 'red',
                slot: o.slot || 'agy:1',
                proxyActive: true,
                proxySummary: 'HTTPS_PROXY=http://host.docker.internal:7897',
                durationMs: 145,
                items: [
                    { id: 'docker_engine', label: 'Docker Desktop Linux 引擎', status: 'green', statusText: '正常', summary: 'Linux 引擎运行中 (Docker 27.4.0)', detail: 'Server.Os = linux', hint: '', durationMs: 30 },
                    { id: 'docker_image', label: '镜像版本 (aihub-agy:017)', status: 'red', statusText: '异常', summary: '镜像过期：缺少 aihub-agy:017', detail: '当前仅有旧镜像：aihub-agy:016', hint: '请在主界面「多开 → 准备镜像」重建 aihub-agy:017', durationMs: 25 },
                    { id: 'slot_auth', label: '所选槽位登录态', status: 'green', statusText: '正常', summary: (o.slot || 'agy:1') + ' 已登录 (dev@example.com)', detail: 'Signed in as dev@example.com', hint: '', durationMs: 55 },
                    { id: 'ag_models', label: 'agy models 连通性', status: 'green', statusText: '正常', summary: '连通正常 · 1 个可用模型', detail: '可用示例：warmed-check-model', hint: '', models: 'warmed-check-model\\tWarmed Check Model', modelsCount: 1, durationMs: 145 },
                    { id: 'workspace_mount', label: '工作区挂载权限', status: 'yellow', statusText: '注意', summary: '可只读挂载（槽位已锁定为只读）', detail: 'demo 只读探测通过', hint: '如需允许写入请在工作目录设置开启读写', durationMs: 48 }
                ]
            });
        }"""
    )
    click("envCheck")
    page.wait_for_selector("#hub_envPanel", state="visible")
    assert page.locator("#hub_envList .envRow").count() == 5
    assert page.get_attribute("#hub_envList .envRow[data-check-id='docker_engine']", "data-status") == "green"
    assert page.get_attribute("#hub_envList .envRow[data-check-id='docker_image']", "data-status") == "red"
    assert page.get_attribute("#hub_envList .envRow[data-check-id='workspace_mount']", "data-status") == "yellow"
    assert "发现 1 项异常" in page.inner_text("#hub_envSummary")
    assert "env-red" in (page.get_attribute("#hub_envDot", "class") or "")
    assert "host.docker.internal:7897" in page.inner_text("#hub_envProxy")
    assert page.evaluate("window.envChecks.at(-1).root === 'demo'")

    for w in [750, 970]:
        page.set_viewport_size(dict(width=w, height=590))
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hubSpace").element_handle()), (w, "envPanel-light")
        page.evaluate("document.body.classList.add('night')")
        verify_night_contrast("#hub_envPanel")
        verify_night_contrast("#hub_envList .envRow")
        assert page.evaluate("el => el.scrollWidth <= el.clientWidth + 1", page.locator("#hubSpace").element_handle()), (w, "envPanel-night")
        page.evaluate("document.body.classList.remove('night')")

    page.evaluate("window.mockEnvCheck = null;")
    page.select_option("#hub_envSlot", "agy:2")
    page.wait_for_function("document.querySelector('#hub_envSummary').classList.contains('env-green')")
    assert "全部通过" in page.inner_text("#hub_envSummary")
    assert "env-green" in (page.get_attribute("#hub_envDot", "class") or "")
    assert page.evaluate("window.envChecks.at(-1).slot === 'agy:2'")
    assert "check-slot-model" in (page.evaluate("localStorage.getItem('aihub.ag.models.v1.agy:2')") or "")
    click("envClose")
    assert page.is_hidden("#hub_envPanel")

    # Test login warmup event sequence: slot-ended invalidates stale cache -> ag-models-warmed refreshes cache & agPanel
    click("agConfig")
    page.select_option("#hub_agSlot", "agy:2")
    page.evaluate("window.emitTauriEvent('slot-ended', { n: 2, login: true, ok: true });")
    page.wait_for_function("localStorage.getItem('aihub.ag.models.v1.agy:2') === null")
    assert "预热" in page.inner_text("#hub_agChoices")

    page.evaluate(
        """window.emitTauriEvent('ag-models-warmed', {
            n: 2,
            slot: 'agy:2',
            ok: true,
            count: 2,
            models: 'gemini-4-neon-high\\tGemini 4 Neon (High)\\ngemini-4-hydrogen-medium\\tGemini 4 Hydrogen (Medium)'
        });"""
    )
    page.wait_for_function("document.querySelectorAll('#hub_agChoices button').length === 2")
    choices_text = page.inner_text("#hub_agChoices")
    assert "gemini-4-neon-high" in choices_text and "gemini-4-hydrogen-medium" in choices_text
    cached_raw = page.evaluate("localStorage.getItem('aihub.ag.models.v1.agy:2')")
    assert cached_raw and "gemini-4-neon-high" in cached_raw and "gemini-4-hydrogen-medium" in cached_raw

    # Failed warmup notification must preserve existing valid cache and show fallback hint
    page.evaluate("window.emitTauriEvent('ag-models-warmed', { n: 2, slot: 'agy:2', ok: false, error: 'network timeout' });")
    assert "network timeout" in page.inner_text("#hub_agChoices")
    assert page.evaluate("localStorage.getItem('aihub.ag.models.v1.agy:2') !== null")
    click("agDone")

    assert not errors, errors
    print("PASS V2")
    browser.close()
