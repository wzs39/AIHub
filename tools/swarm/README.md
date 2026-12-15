# AIHub 后台自动协作

## 启动

在 AIHub 源码根目录打开 PowerShell。需要 Windows 10/11、Git、Python 3.10+ 和已启动的 Docker Desktop Linux 引擎。桌面构建仍使用项目原有的 Rust/Tauri 脚本。

```powershell
./tools/swarm/start.ps1 -Build -ImportLocalAuth
./tools/swarm/start.ps1 -CheckModels
./build.ps1
```

`-ImportLocalAuth` 首次使用时可将本机 Codex 登录文件和 Gemini OAuth 登录文件导入各自的协作配置目录。它只导入缺失的文件，服务与原终端可各自刷新登录。也可以在启动服务的同一个 PowerShell 会话配置 `OPENAI_API_KEY` 与 `GEMINI_API_KEY`，或为 Gemini 配置 Vertex 的 `GOOGLE_GENAI_USE_VERTEXAI=true`、`GOOGLE_CLOUD_PROJECT`、`GOOGLE_CLOUD_LOCATION` 与指向有效 ADC 文件的 `GOOGLE_APPLICATION_CREDENTIALS`。可用 `AIHUB_GEMINI_MODEL` 指定 Gemini 模型。模型认证以实际调用结果为准。重启服务后才会读取新的启动环境变量。

通过 `dist/AIHub.exe` 打开「协作空间」，选择有提交记录的 Git 仓库根目录，进入「后台自动协作」。填写开发目标和在 Linux 容器里执行的验收命令。提交会立即得到任务 ID。关窗、重新打开项目或刷新页面后，可从历史任务恢复视图。已验收的结果可用「导入本地分支」写入 `codex/aihub/<id>`，之后按项目流程查看或合并该分支。旧入口「原协作模式」可直接使用，桌面二进制升级仍可用 `./build.ps1 -Rollback` 回退。

`-Check` 检查 Docker、两个 CLI 版本、挂载往返、Git、npm、DNS 和模型端点的 TLS。`-CheckModels` 另外发起两次真实模型调用，要求文件工具读取独立的深层样本并通过 MCP 回传只有操作协议中出现的校验标记。项目路径和主机服务可单独指定。带 `--models` 时，选定的诊断文件会交给两家模型服务读取。

```powershell
$state = Join-Path $env:LOCALAPPDATA 'AIHubLite/swarm'
python tools/swarm/check.py --state $state --models --project 'C:/path/to/repo' --file 'src/deep/example.txt'
python tools/swarm/check.py --state $state --host-url http://host.docker.internal:48264/health
python tools/swarm/validate.py --state $state
```

自检只需报告 HTTP 状态码来验证主机服务可达。未提供服务令牌时，AIHub 的健康端点会返回 401。代理变量由服务传入需要联网的容器。企业 CA 可用 `AIHUB_CA_CERT` 指定 PEM 文件。Node、Python、Git、Bash 和 curl 随镜像提供。需要 Rust、系统包或项目专用构建依赖时，可在 `aihub-swarm:1` 上增加镜像层，并通过 `AIHUB_SWARM_IMAGE` 指定已构建的本地镜像。Windows 专用 Tauri 测试仍在 Windows 运行。

## Gemini 网页调研

「后台自动协作」里的「Gemini 网页调研」用于公开资料搜集。纯调研复用任务历史和事件流，无需 Git、Docker 或 CLI 认证。「网页调研后开发」把调研报告放在开发前面。报告回传后先在桌面预览，再点「采用报告并启动开发」。调度器把报告作为参考交给规划者，之后由原有 CLI 流程完成开发和验收。

首次连接：

1. 在旧后台服务空闲时重启为新版。已有 Docker 镜像可运行 `./tools/swarm/start.ps1`。只启用调研时可运行 `./tools/swarm/start.ps1 -ResearchOnly`。
2. 安装 `uv` 后运行下方命令启动 MCP。它只监听本机 `127.0.0.1:48265`。Gemini 需要能访问的 HTTPS 入口。用已有 HTTPS 反代转发该进程的 `/mcp`，启用该路径的限流并关闭请求正文日志。调度器的 48264 端口只用于本机。
3. 在 Gemini 网页的 Settings → Connected Apps → Add a custom app 填写这个 HTTPS URL，并命名为 **AIHub Research**。也可以从 Gemini Apps Developer Mode 验证三个工具。Google 帮助目前将自定义应用列为面向在美国、年满 18 岁、已启用历史记录的个人账号的英文功能，入口以登录后的账号实际可见为准。[Google 自定义应用](https://support.google.com/gemini/answer/17209137) · [Google 开发者模式](https://developers.google.com/connected-apps/mcp/dev-mode/usage)
4. 在 AIHub 提交公开问题并复制提示词。在 Gemini 网页聊天里用 `@` 选中 AIHub Research，把提示词发送一次。Gemini 通过 MCP 读取问题，可以报告进度，完成后提交正文与引用。网页需要你启动一次会话，Google 也可能要求确认工具调用。

```powershell
uv run --locked --script tools/swarm/research_mcp.py --public-url 'https://your-mcp-host.example/mcp'
python -X utf8 tools/swarm/check_research.py
```

省略 `--public-url` 时可在本机测试 MCP。自检使用真实 Streamable HTTP 和临时 SQLite，验证工具发现、票据隔离、有效报告回传、无效来源拒绝、进度补发和取消。外部 HTTPS 部署及 Google 账户连接需要另行验证。

MCP 工具只接受单任务票据，用于取题、报进度和提交报告。题目来自单独的公开问题字段。工作区路径、文件、Git、Shell、聊天历史和开发目标均未暴露给连接器。链接是 Gemini 回传的引用，AIHub 校验 URL 结构并保存在报告中。关闭桌面不影响回传。取消或超过总任务截止时间后，AIHub 拒绝回传。网页侧已经开始的生成请在 Gemini 网页停止。浏览器内生成的 Token 和费用不计入 CLI 预算。

已核对 [gemini-web-agent](https://github.com/HuggingBunny/gemini-web-agent/tree/25fcbebd7883361aac9af63b8829226f42681207) 的 Playwright 控制和 [Gemini Bridge](https://github.com/Sword-New-New/Gemini-Bridge) 的官方连接器路线。Gemini 的公开 `robots.txt` 限制聊天路径的自动访问。此实现采用 Google 官方自定义应用接口及 [Python MCP SDK 2.3.0](https://github.com/modelcontextprotocol/python-sdk/releases/tag/v2.3.0)，仅提供调研任务所需的工具。[Gemini robots.txt](https://gemini.google.com/robots.txt) · [Google 服务条款](https://policies.google.com/terms)

## 现有问题和证据

- 旧协作流程在 `ui/collab.js` 的 `launch` 处理器里逐步等待每轮，依赖关系固定为相邻任务。Rust 的 `execute_with_stderr` 已经逐行消费 stdout 和 stderr，能发出实时事件。旧流程没有跨页面生命周期的调度状态或可按序号补发的事件库。
- 旧 Rust 桥接在 `src/task_ai.rs` 对子进程设置 600 秒上限，Antigravity 还传入 `--print-timeout 9m`。代码会在 Tauri 关闭窗口时停止旧任务。没有证据表明观察到的约 15 分钟由 Docker、模型供应商或网关强制执行。
- 两个在运行的旧 Antigravity 终端挂载配置不同。其中一个只有账号卷，另一个把 AIHub-Analysis 挂到 `/workspace`。在后者实际观察到 `coach` 的 UID/GID 为 10001，工作目录为 `/workspace`，且该路径是 9p 挂载。普通 shell 和 Antigravity 1.5.31 的只读文件工具都成功读取了 `src/main.rs`。旧协作容器会从调用参数重新选取挂载，离线只读任务带 `--network=none`，旧调用还显式关闭打印模式的技能展开。原先出错的具体路径和报错未提供，以上证据未定位原个案。
- 新 Gemini CLI 首次真实调用返回目录未受信任。新入口只对这次非交互启动时显式挂载的项目使用会话信任，并允许预置的 AIHub MCP。Codex 0.177.4 在当前 Docker Desktop 中直接运行 `codex sandbox linux -- /bin/true` 时，bubblewrap 报无法创建用户命名空间。Codex 用 AIHub 的目录、文件和差异工具继续工作。Docker 的默认 seccomp、权限降级和项目绑定仍生效。Gemini 使用原生文件工具和 AIHub 消息工具。[Codex 非交互模式](https://learn.chatgpt.com/docs/non-interactive-mode) · [Gemini 受信任目录](https://geminicli.com/docs/cli/trusted-folders/#headless-and-automated-environments)
- 新容器默认 UID/GID 为 1000。Windows 绑定中测得目录与样本为 `0777 0:0`，容器写入后 Windows 用户可直接编辑。真正任务从已提交 HEAD 创建独立的 Git 检出，改动实时落在宿主的任务目录。Linux 容器中的数字 UID/GID 不会同步为 Windows 文件所有者。文件诊断会看到符号链接终点和覆盖的子挂载。AIHub 文件工具拒绝逃出工作区的路径，写工具拒绝通过符号链接写入。[Docker Desktop 权限说明](https://docs.docker.com/desktop/troubleshoot-and-support/troubleshoot/topics/) · [Docker 绑定挂载](https://docs.docker.com/engine/storage/bind-mounts/)

## 调度和恢复

Windows 调度器只监听 `127.0.0.1:48264`。Tauri 使用保存于用户目录的本地随机服务令牌请求 API。每轮由同一 Docker 镜像创建独立容器。原始仓库提供已提交的基线，独立检出绑定到 `/workspace`。分析、规划和审查阶段的项目挂载只读，实施阶段只允许写自己的检出，Git 元数据单独只读。验收使用待验收提交的临时检出，默认断网、无模型凭据。工作容器不持有 Docker socket。这里沿用 Docker Desktop 自带的 Linux 引擎及其底层虚拟化，用户无需另建虚拟机。

SQLite WAL 保存任务图、消息、分发记录和事件序号。每次提交使用请求 ID 去重。一个服务按序调度多个总任务，每个总任务按照依赖和并行预算调度子任务。各自的输出提交先在隔离检出中建立，集成冲突可在更新后的集成提交上尝试一次或多次有预算的修复。调度器根据待解决的问题启动协调回合，在审查或独立验收发现问题时增加修复任务。通过交叉审查和真实验收命令后才生成 Git bundle。导入再次验证 Git 对象和目标分支，不改现有工作目录。验收命令、轮询超时、总任务截止时间、单轮时限和空闲时限各自独立。

唯一的操作协议位于 [SKILL.md](SKILL.md)。镜像为两种 CLI 安装入口，并提供只读取同一份协议的 MCP 工具。消息由发件人、收件任务、类型和回执关联。入队表示服务持久化了消息。CLI 启动后才记录交给该轮，通过 `receive` 工具成功返回才记录 Agent 已读取。消息进入下一轮投递。Codex 的 App Server 另外支持 `turn/steer`，Gemini CLI 提供 ACP。当前使用的是 `codex exec --json` 和 Gemini 的 headless `stream-json`，所以正在生成的轮次不接收新的用户输入。关闭或刷新前端不会关闭后台进程。[Codex App Server](https://learn.chatgpt.com/docs/app-server) · [Gemini Headless CLI](https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/headless.md)

事件通过 Tauri 的游标长轮询补发，无需安装 WebSocket 或 Web 服务框架。详情显示回复、工具名与状态、退出码、消息、独立测试输出、错误和心跳。普通文本输出标为非结构化。模型内部思考不进入事件界面。60 秒没有输出仅显示静默提示，到达用户设置的空闲时限才取消本轮。暂停在当前工作轮完成后生效。取消移除当前任务关联的容器并保留工作现场。调度器异常退出后，重启会清理记录中的容器，将中断任务标为失败并保留已完成记录和检出。新的提交从已记录的 Git 基线开始，旧的副作用不会自动重放。仍在排队的任务继续调度。

费用估算使用用户为各 CLI 填写的每百万 Token 估算价和 CLI 上报的用量。每轮结束后重新评估预算，缺失用量时暂停继续消耗已启用的估算预算。单轮请求和已并行启动的轮次可能跨过上限。需要硬性金额限制时由模型供应商的账户预算负责。验收缓存按任务保存，任务历史、Git 对象、配置、会话和日志位于 `%LOCALAPPDATA%/AIHubLite/swarm`。运行历史可能包含项目上下文，应作为本机私有数据处理。

## 复用评估

评估核对了 2026 年 12 月 15 日可得的发布标签、许可证及相应源码入口。运行验证针对本项目落地的原生 CLI、Git、Docker 和 SQLite。

| 候选 | 核对结果和本次取舍 |
|---|---|
| Scion v0.4.0 和 agent-team `fa07e578d7b7`，Apache-2.0 | Scion 有 Gemini 默认配置、可安装的 Codex harness 和消息接口。agent-team 提供角色模板和技能。本机已有 Tauri 项目入口，采用 Scion 会另外引入 Hub、harness 管理和项目元数据。保留为需要共享 Hub 时的候选。[Scion harness 配置](https://github.com/GoogleCloudPlatform/scion/blob/v0.4.0/harnesses/README.md) · [agent-team 模板](https://github.com/scion-frontiers/agent-team/tree/fa07e578d7b7) |
| desplega-ai/agent-swarm v2.19.4，MIT | 已有 Codex adapter、Gemini ACP 目标、会话、事件和任务后端源码，是两个 CLI 的完整运行时候选。部署其 API、runner 和数据迁移需要单独验证 Windows bind、账号与项目权限。当前接入使用原生 CLI 事件及现有桌面界面。[Gemini ACP 目录](https://github.com/desplega-ai/agent-swarm/blob/v2.19.4/src/providers/acp-target-catalog.ts) · [Codex adapter](https://github.com/desplega-ai/agent-swarm/blob/v2.19.4/src/providers/codex-adapter.ts) |
| Agent Orchestrator v0.16.0，Apache-2.0 | 仓库已迁移到 OrchestratorInc。源码有 Gemini 和 Codex adapter，并提供独立桌面前端、项目、worktree 和审查入口。采用它会引入第二个桌面应用的项目与会话体系。[发布源码](https://github.com/OrchestratorInc/agent-orchestrator/tree/v0.16.0) |
| AGTX v1.0.6，Apache-2.0 | Rust TUI 已支持 Codex 和 Gemini 的阶段切换及 tmux/worktree。自主调度器明确标为实验性，发布标签中有 MCP 实现。当前 UI 集成未依赖 Linux tmux。[AGTX 发布说明及实现](https://github.com/fynnfluegge/agtx/tree/v1.0.6) |
| Docker Agent v1.171.0 和 docker/skills v0.3.1，Apache-2.0 | 技能发现、过滤、自动打包、YAML `sub_agents` 委派和 ACP 接口均有发布说明。外部 Codex/Gemini CLI 的会话及双端回执未在此项目运行验证。当前只需安装一份项目协议并验证两端的实际工具调用。[Docker Agent 委派](https://docs.docker.com/ai/docker-agent/) · [Docker Agent 技能实现](https://github.com/docker/docker-agent/blob/v1.171.0/docs/features/skills/index.md) · [Docker Skills 安装](https://docs.docker.com/ai/skills/install/) |
| packnplay v1.3.0，README 标明 MIT | 能启动 Gemini、Codex 和管理开发容器及 worktree。命令生命周期可作为参考，任务调度及消息存储由本实现处理。GitHub API 的该仓库许可证字段为空，标签 README 明示 MIT。[packnplay 源码及许可证说明](https://github.com/obra/packnplay/blob/v1.3.0/README.md) |

## 本机验证记录

| 项目 | 实测结果 |
|---|---|
| 文件与操作协议 | Docker 中真实运行 Gemini CLI 0.73.0 与 Codex CLI 0.177.4，两者都读取了深层随机样本并通过 MCP 回传协议中的校验标记。对现有项目的 `ui/swarm.js` 重复诊断也成功。Codex 用 MCP 文件工具代替当前 Docker 环境无法启动的 bubblewrap shell。 |
| 自动规划、交接和集成 | 任务 `8d473e5dad7349df8511164778f8c41f` 从目标生成真实依赖图，Gemini 发出了 `forty-two`，Codex 读到回执后写入共享检出。Codex 受阻时还通过既有会话收到了 Gemini 协调者的答复。独立验收退出码为 0，两次导入得到同一个分支提交，主机原来的未提交文件保留。 |
| 并发和中断 | 任务 `d29f232e0ac2420d91d39233ac07f9dc` 中两种 CLI 的独立分析回合实际重叠。完成开发、严格字节检查与交叉审查后，验证脚本向验收容器发出 `docker kill`。服务记录退出码 137、清理容器并标记失败。验证脚本确认已完成子任务的尝试次数与提交号都没有变化。 |
| 取消和调度器恢复 | 任务 `d0602cbc3d5845e8be3d81fb54fd3303` 的真实验收容器成功输出内容校验结果。随后 API 取消请求使任务进入 `cancelled`，清除容器并保留主机编辑。另一个隔离服务在任务 `3aaa6d2f139244bdb9ce9ce596c62687` 的容器启动后被强制终止。重启后清理了遗留容器、保留了既有历史并记录任务失败，同一请求 ID 不再派发。 |
| 原生窗口重连 | 从新版 Tauri 窗口提交任务 `916b302299d642ecaa71b43a92458971`。Gemini 执行中关闭整个应用，确认原桌面进程退出。关窗期间调度器和同一 Gemini 容器继续运行，从事件 501 推进到至少 517，包含深层文件读取及真实交接消息。重新启动桌面应用、选择原项目后，面板自动选回同一任务并补回上述事件。任务随后退出验收码 0，通过原生按钮导入本地分支，独立核对了提交与 23 字节的结果文件。 |
| 长执行 | 独立 Docker 探针运行 930 秒并成功退出。完整协作任务 `89afab7adc4b49369994ebc822238704` 用时 1,396 秒，验收容器持续输出 31 条进度记录并退出 0。验证脚本从断点补回了事件，并将已审查提交导入本地分支，保留了原有未提交编辑。 |
| 兼容性 | `tests::usage` 原先直接使用本机最新的 Codex 会话。实际会话中存在已完成但只有 `token_count.info = null` 的记录。用量面板现在回溯到最近一份有已完成回合用量的会话，测试改用独立的固定样本覆盖同日、跨日、无用量与未完成回合。Rust 全量测试 60 项及 7 个 Python/Playwright 脚本全部通过。 |
