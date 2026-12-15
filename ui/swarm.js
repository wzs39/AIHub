const modal = document.createElement('dialog')
modal.id = 'swarmSpace'
modal.innerHTML = `
<header><strong>后台自动协作</strong><output id="swarmRoot"></output><button type="button" id="swarmClose">关闭</button></header>
<form id="swarmForm">
  <label>任务类型<select id="swarmMode">
    <option value="development">代码开发</option>
    <option value="research">Gemini 网页调研</option>
    <option value="mixed">网页调研后开发</option>
  </select></label>
  <label id="swarmQueryRow" hidden>发给 Gemini 网页的公开调研问题<textarea id="swarmQuery" maxlength="4000"></textarea></label>
  <label id="swarmGoalRow">开发目标<textarea id="swarmGoal" maxlength="8000" required></textarea></label>
  <label id="swarmVerifyRow">Docker 验收命令<input id="swarmVerify" maxlength="1500" placeholder="例如 python3 -m unittest" required></label>
  <details id="swarmOptions"><summary>执行预算与测试网络</summary>
    <div class="swarmOptions">
      <label>规划者<select id="swarmPlanner"><option value="codex">Codex CLI</option><option value="gemini">Gemini CLI</option></select></label>
      <label>并行数<input name="parallel" type="number" min="1" max="4" value="2" required></label>
      <label>修复或重试轮数<input name="retries" type="number" min="0" max="3" value="1" required></label>
      <label>最多模型调用<input name="calls" type="number" min="4" max="40" value="16" required></label>
      <label>每轮最多工具调用<input name="tool_calls" type="number" min="8" max="200" value="48" required></label>
      <label>已计量 Token 上限（0 为关闭）<input name="tokens" type="number" min="0" max="10000000" value="0" required></label>
      <label>总截止秒数<input name="deadline" type="number" min="30" max="86400" value="7200" required></label>
      <label>单轮 CLI 秒数<input name="turn_timeout" type="number" min="10" max="14400" value="1800" required></label>
      <label>验收命令秒数<input name="test_timeout" type="number" min="10" max="14400" value="1800" required></label>
      <label>空闲超时秒数（0 为关闭）<input name="idle_timeout" type="number" min="0" max="7200" value="0" required></label>
      <label>费用估算上限（美分，0 为关闭）<input name="cost_cents" type="number" min="0" max="100000" value="0" required></label>
      <label>Codex 每百万 Token 估算价（美分）<input name="codex_rate" type="number" min="0" max="100000" value="0" required></label>
      <label>Gemini 每百万 Token 估算价（美分）<input name="gemini_rate" type="number" min="0" max="100000" value="0" required></label>
      <label class="swarmCheck"><input id="swarmNet" type="checkbox">允许验收容器联网</label>
    </div>
  </details>
  <small id="swarmModeHelp">从项目已提交的 HEAD 开始。两种 CLI 会发起真实模型调用。通过验收后可将结果导入本地分支。</small>
  <button type="submit" class="primary" id="swarmSubmit">提交后台任务</button>
</form>
<div class="swarmBar"><label>历史任务<select id="swarmRuns" aria-label="历史任务"></select></label><button id="swarmRefresh">刷新</button><output id="swarmNotice" aria-live="polite"></output></div>
<section id="swarmDetail" hidden>
  <div class="swarmBar"><strong id="swarmStatus"></strong><small id="swarmBudget"></small>
    <button id="swarmPause">本轮后暂停</button><button id="swarmResume">继续任务</button>
    <button id="swarmCancel" class="danger">取消任务</button><button id="swarmImport">导入本地分支</button>
  </div>
  <p id="swarmObjective"></p>
  <section id="swarmResearch" hidden aria-label="Gemini 网页调研">
    <h3>Gemini 网页调研</h3>
    <p id="swarmResearchHint"></p>
    <div class="swarmBar"><button id="swarmCopyResearch">复制给 Gemini 的提示词</button>
      <button id="swarmAcceptResearch" class="primary">采用报告并启动开发</button></div>
    <pre id="swarmReport" tabindex="0" aria-label="调研报告" hidden></pre>
    <ul id="swarmSources"></ul>
  </section>
  <div class="swarmColumns">
    <div><h3>任务与依赖</h3><ul id="swarmTasks"></ul><h3>消息</h3><ul id="swarmMessages"></ul></div>
    <div><h3>运行事件</h3><pre id="swarmEvents" tabindex="0" role="log" aria-label="运行事件"></pre></div>
  </div>
  <div class="swarmBar" id="swarmSendBar">
    <select id="swarmRecipient" aria-label="消息接收者"></select>
    <input id="swarmText" maxlength="2000" placeholder="接收者会在下一轮收到消息">
    <button id="swarmSend">排队投递</button>
  </div>
</section>`
document.body.append(modal)
const find = name => modal.querySelector('#swarm' + name)
const invoke = window.__TAURI__.core.invoke
const api = (op, fields = {}) => invoke('swarm_request', {root, payload: {op, ...fields}})
const names = {
  queued: '排队中', planning: '规划中', running: '运行中', paused: '已暂停', waiting_input: '等待输入',
  cancelling: '正在取消', completed: '已验收', failed: '失败', cancelled: '已取消', done: '已完成',
  interrupted: '已中断', cli_received: '已交给 CLI', presented: 'Agent 已读取',
  turn_started: '开始本轮', turn_ended: '本轮结束', task_started: '开始子任务', task_completed: '子任务完成',
  tool: '调用工具', tool_result: '工具结果', output: '回复', unstructured_output: '非结构化输出',
  diagnostic: 'CLI 诊断', heartbeat: '心跳', task_blocked: '受阻', task_failed: '子任务失败',
  review_result: '交叉审查', test_started: '开始独立验收', test_output: '测试输出', test_failed: '验收失败',
  session: '会话', turn_result: '轮次用量', plan_saved: '已保存任务图', plan_adjusted: '已调整计划',
  message_queued: '消息入队', imported: '已导入分支', retry: '重新排队', integration_started: '集成子任务',
  file_read: '文件读取', file_written: '文件写入', skill_opened: '已读取操作协议', usage_unavailable: '本轮用量缺失',
  cleanup_failed: '清理待确认', unblocked: '阻塞已解除',
  'gemini-web': 'Gemini 网页',
  research_queued: '等待在 Gemini 网页发起', researching: 'Gemini 网页调研中',
  research_ready: '报告待确认', research_started: 'Gemini 通过 MCP 取题',
  research_progress: '调研进度', research_saved: '已通过 MCP 收到报告', accept_research: '已采用调研报告',
}
const done = new Set(['completed', 'failed', 'cancelled'])
const waitingForWeb = new Set(['research_queued', 'researching', 'research_ready'])
let root, selected, epoch = 0, after = 0, timer, events = [], pending = null
const label = value => names[value] || value
function button(name, callback) {
  const el = find(name)
  el.onclick = async () => {
    if (el.disabled) return
    el.disabled = true
    try { await callback() }
    catch (error) { find('Notice').textContent = String(error) }
    finally { el.disabled = false }
  }
}
function setRows(element, values) {
  element.replaceChildren(...values.map(value => {
    const item = document.createElement('li')
    item.textContent = value
    return item
  }))
}
function selectOptions(element, values, remember) {
  element.replaceChildren(...values.map(([id, name]) => new Option(name, id)))
  if (values.some(([id]) => id === remember)) element.value = remember
}
function render(job) {
  find('Detail').hidden = false
  const webOnly = job.mode === 'research'
  const webWaiting = waitingForWeb.has(job.state)
  const status = webOnly && job.state === 'completed' ? '已收到调研报告' : label(job.state)
  const active = [...new Set(Object.values(job.active))]
  find('Status').textContent = status + (job.control === 'pause' && job.state !== 'paused' ? ' · 暂停待生效' : '') +
    (active.length ? ' · ' + active.map(label).join('、') : '')
  const end = done.has(job.state) ? (job.finished || job.updated) * 1000 : Date.now()
  const cost = job.limits.cost_cents ? ` · 估算 ${((job.cost_micros || 0) / 1000000).toFixed(2)}/${job.limits.cost_cents} 美分` : ''
  const elapsed = `经过 ${Math.max(0, Math.floor((end - job.created * 1000) / 1000))} 秒`
  find('Budget').textContent = webOnly ? elapsed : `${elapsed} · CLI ${job.calls}/${job.limits.calls} 轮 · 已计量 ${job.tokens} token${cost}`
  find('Objective').textContent = (job.goal || job.research_query || '') + (job.error ? '\n' + job.error : '')
  find('Pause').hidden = done.has(job.state) || webWaiting || Boolean(job.control)
  find('Resume').hidden = job.control !== 'pause' || done.has(job.state)
  find('Cancel').hidden = done.has(job.state) || job.state === 'cancelling'
  find('Import').hidden = job.state !== 'completed' || !job.bundle
  find('Research').hidden = !job.research_query
  find('CopyResearch').hidden = !['research_queued', 'researching'].includes(job.state)
  find('AcceptResearch').hidden = job.state !== 'research_ready'
  find('ResearchHint').textContent = find('CopyResearch').hidden ? '' :
    '在 gemini.google.com 的聊天中选中 AIHub Research 自定义连接器，粘贴并发送提示词。进度和报告会通过 MCP 回到这里。'
  find('Report').hidden = !job.research_report
  find('Report').textContent = job.research_report?.text || ''
  setRows(find('Sources'), (job.research_report?.sources || []).map(source => `${source.title} · ${source.url}`))
  const tasks = Object.values(job.tasks)
  setRows(find('Tasks'), tasks.map(task => {
    const deps = task.depends_on.length ? ` · 依赖 ${task.depends_on.join('、')}` : ''
    const activity = task.last_activity ? ` · 最近活动 ${new Date(task.last_activity * 1000).toLocaleTimeString()}` : ''
    const quiet = task.idle >= 60 ? ` · ${task.idle} 秒无输出` : ''
    return `${task.id} · ${task.title} · ${label(task.engine)} · ${label(task.status)} · 尝试 ${task.attempts}${deps}${activity}${quiet}\n验收 ${task.acceptance}${task.error ? '\n' + task.error : ''}`
  }))
  setRows(find('Messages'), job.messages.map(message => {
    const state = Object.entries(message.delivery).map(([id, receipt]) => `${id} ${label(receipt.state)}`).join('、')
    const closed = done.has(job.state) || (job.tasks[message.to]?.status === 'done')
    const delivered = state || (message.to === 'user' ? '已显示给用户' : closed ? '已关闭 · 未投递' : '等待下轮')
    return `${message.from} → ${message.to} · ${message.kind} · ${delivered}\n${message.text}`
  }))
  const recipient = find('Recipient')
  selectOptions(recipient, [['all', '所有后续轮次'], ['coordinator', '协调者'],
    ...tasks.filter(task => task.status !== 'done').map(task => [task.id, task.title])], recipient.value)
  find('SendBar').hidden = done.has(job.state) || webWaiting || job.state === 'cancelling'
}
function showEvents(batch) {
  const log = find('Events')
  const atBottom = log.scrollTop + log.clientHeight >= log.scrollHeight - 48
  for (const event of batch) {
    const data = event.data
    const time = new Date(event.at * 1000).toLocaleTimeString()
    const tool = data.tool ? data.tool + (data.path ? ' ' + data.path : '') : data.path
    const detail = data.text || tool || data.commit || data.session || (data.state && label(data.state)) ||
      (Number.isInteger(data.sources) ? `${data.sources} 条来源` : '') ||
      (event.kind === 'heartbeat' ? `${data.elapsed} 秒 · ${data.idle} 秒无输出` : '')
    const result = (data.result ? ' · ' + data.result : '') +
      (Number.isInteger(data.exit_code) ? ' · exit ' + data.exit_code : '')
    events.push(`${time} ${data.task || data.engine || ''} ${label(event.kind)} ${detail}${result}`.trim())
  }
  events = events.slice(-500)
  log.textContent = events.join('\n')
  if (atBottom) log.scrollTop = log.scrollHeight
}
async function poll(generation) {
  if (!selected || !modal.open || generation !== epoch) return
  let interval = 75
  try {
    const snapshot = await api('status', {id: selected, after, wait: 5})
    if (!modal.open || generation !== epoch) return
    render(snapshot.job)
    if (snapshot.events.length) {
      showEvents(snapshot.events)
      after = snapshot.events.at(-1).seq
    }
    if (snapshot.events.length === 250) interval = 0
    if (find('Notice').dataset.connection === 'lost') find('Notice').textContent = '已重连，事件已补发'
    find('Notice').dataset.connection = 'ready'
    if (snapshot.events.length < 250 && done.has(snapshot.job.state)) return
  } catch (error) {
    if (generation !== epoch) return
    find('Notice').dataset.connection = 'lost'
    find('Notice').textContent = `连接中断，正在重试 · ${error}`
    interval = 2500
  }
  if (modal.open && generation === epoch) timer = setTimeout(() => poll(generation), interval)
}
function refreshSelected() {
  clearTimeout(timer)
  return poll(++epoch)
}
function switchRun(id) {
  clearTimeout(timer)
  selected = id
  after = 0
  events = []
  find('Events').textContent = ''
  find('Detail').hidden = true
  if (id) localStorage.setItem('aihub.swarm.' + root, id)
  return poll(++epoch)
}
async function refresh(preferred = selected) {
  const project = root
  const list = await api('list')
  if (project !== root || !modal.open) return
  selectOptions(find('Runs'), list.map(job => [job.id,
    `${job.state === 'completed' && job.mode === 'research' ? '已收到调研报告' : label(job.state)} · ${(job.goal || job.research_query || '').slice(0, 65)}`]), preferred)
  await switchRun(find('Runs').value)
}
button('Close', () => modal.close())
button('Refresh', () => refresh())
for (const [name, op] of [['Pause', 'pause'], ['Resume', 'resume'], ['Cancel', 'cancel']]) {
  button(name, async () => {
    await api(op, {id: selected})
    await refreshSelected()
  })
}
button('CopyResearch', async () => {
  const {ticket} = await api('research_prompt', {id: selected})
  const prompt = `使用 AIHub Research 连接器。调用 get_research_task 领取此任务，ticket 为 ${ticket}。
仅搜索公开资料，优先使用一手来源。请简要说明证据和不确定性，提供真实的公开来源链接。
如需更新进度，调用 report_research_progress。完成后调用 submit_research_report，传入同一 ticket、报告和来源。请勿在聊天输出或报告中重复票据。`
  await navigator.clipboard.writeText(prompt)
  find('Notice').textContent = '已复制。请在 Gemini 网页选中 AIHub Research 后粘贴并发送。'
})
button('AcceptResearch', async () => {
  await api('accept_research', {id: selected})
  await refreshSelected()
})
button('Import', async () => {
  const result = await api('import', {id: selected})
  find('Notice').textContent = `已导入 ${result.branch} · ${result.commit.slice(0, 12)}`
})
button('Send', async () => {
  const text = find('Text').value.trim()
  if (!text) return
  await api('message', {id: selected, to: find('Recipient').value, text})
  find('Text').value = ''
  find('Notice').textContent = '消息已排队'
  await refreshSelected()
})
find('Runs').onchange = () => switchRun(find('Runs').value)
function updateMode() {
  const mode = find('Mode').value
  const webOnly = mode === 'research'
  const hasResearch = mode !== 'development'
  for (const name of ['Goal', 'Verify']) {
    find(name + 'Row').hidden = webOnly
    find(name).disabled = webOnly
    find(name).required = !webOnly
  }
  find('QueryRow').hidden = !hasResearch
  find('Query').disabled = !hasResearch
  find('Query').required = hasResearch
  find('Options').hidden = webOnly
  for (const input of find('Options').querySelectorAll('input,select')) input.disabled = webOnly
  find('ModeHelp').textContent = hasResearch
    ? '在网页发起调研后，Gemini 通过 MCP 取题并回传报告。只发送上方的公开问题。'
    : '从项目已提交的 HEAD 开始。通过交叉审查和 Docker 验收后可导入本地分支。'
}
find('Mode').onchange = updateMode
find('Form').onsubmit = async event => {
  event.preventDefault()
  const form = event.target
  const mode = find('Mode').value
  const goal = find('Goal').disabled ? '' : find('Goal').value.trim()
  const verify = find('Verify').disabled ? '' : find('Verify').value.trim()
  const research_query = find('Query').disabled ? '' : find('Query').value.trim()
  if ((mode !== 'research' && (!goal || !verify)) || (mode !== 'development' && !research_query)) return
  const project = root
  find('Notice').textContent = ''
  find('Submit').disabled = true
  try {
    const fields = {mode, goal, verify, research_query, planner: find('Planner').value, test_network: find('Net').checked,
      limits: Object.fromEntries([...new FormData(form)].map(([key, value]) => [key, Number(value)]))}
    const fingerprint = JSON.stringify([project, fields])
    if (pending?.fingerprint !== fingerprint) pending = {id: crypto.randomUUID().replaceAll('-', ''), fingerprint}
    const submitted = await api('submit', {id: pending.id, ...fields})
    pending = null
    if (project === root && modal.open) {
      const notice = mode === 'development' ? '任务已提交至后台' : '调研已排队，请复制提示词到 Gemini 网页发起'
      form.reset()
      find('Mode').value = mode
      updateMode()
      find('Notice').textContent = notice
      await refresh(submitted.id)
    }
  } catch (error) {
    find('Notice').textContent = String(error)
  } finally {
    find('Submit').disabled = false
  }
}
updateMode()
modal.onclose = () => {
  ++epoch
  clearTimeout(timer)
}
document.addEventListener('aihub:swarm', async event => {
  root = event.detail.root
  clearTimeout(timer)
  ++epoch
  selected = null
  after = 0
  events = []
  find('Root').textContent = root
  find('Root').title = root
  find('Notice').textContent = ''
  find('Runs').replaceChildren()
  find('Events').textContent = ''
  find('Detail').hidden = true
  if (!modal.open) modal.showModal()
  try { await refresh(localStorage.getItem('aihub.swarm.' + root)) }
  catch (error) { find('Notice').textContent = String(error) }
})
