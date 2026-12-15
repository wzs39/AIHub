# AIHub 0.32

Windows 本地工作台，使用 Rust、Tauri 2、WebView2 和本地 HTML。启动时只展示缓存，查询由手动操作或未来的额度重置计时触发。不要同时运行旧版本。

## 构建和升级

需要 Windows 10/11、WebView2、Rust MSVC 和 Visual Studio C++ Build Tools，在工程目录用 PowerShell 运行以下命令。

    ./build.ps1

入口固定为 dist/AIHub.exe。先退出当前程序，再拉取代码并重新运行脚本。编译成功后才替换主程序，保留上一次本地构建。运行 ./build.ps1 -Rollback 可恢复上一版。初次安装没有回滚副本。没有自动下载或后台更新服务。

## 可选组件

- 账号查询依赖用户目录下的 Python 3.13，路径为 %LOCALAPPDATA%/Programs/Python/Python313/python.exe。网页用量读取另需 websocket-client。浏览器绑定使用 Edge。
- Codex 需要标准安装的 Node.js 和 npm 全局安装的 Codex CLI。默认环境为用户目录下的 .codex。其他环境在 %LOCALAPPDATA%/AIHubLite/profiles。
- 本机 Antigravity CLI 放在 %LOCALAPPDATA%/AIHubLite/tools/agy.exe。独立终端使用 Docker Desktop 用户版 Linux 引擎。在多开面板准备镜像，首次手动登录，之后打开终端。每个编号使用独立持久卷，删除卷会丢失数据。
- Gemini 额度以官网为准，手动记录。Codex 额度与网页消息次数分开。首次安装请手动同步或刷新一次。

## 工作台

协作空间的「后台自动协作」用 Gemini CLI 和 Codex CLI 在 Docker 中开发，并可通过 Gemini 网页的官方 MCP 连接器收集公开资料。Windows 上常驻的调度服务保存任务和事件。启动、自检和连接器配置见[后台协作手册](tools/swarm/README.md)。

工具菜单提供本机诊断、排序和偏好备份。每天打开时保存外观、字体、排序模式、隐私开关和提醒偏好，最多七份。副本位于本机 WebView 存储，清除应用数据也会清除副本。不会备份账号、登录信息、备注、对话或项目。恢复后重启。
卡片按宽度切换一至四列，置顶优先。状态基于最近快照。额度过期后请核实，异常后不会自动重试。
内嵌终端支持两个标签分屏、全屏和 Ctrl 加滚轮调字号。点击分屏选择当前终端，关闭工作台前请保存工作。Ctrl+Alt+H 隐藏或唤起。托盘菜单可退出。
资源面板按需读取容器占用。选择空闲环境可手动限制至半核或解除限制，仅适用于本程序启动的带标签终端。不会根据键盘空闲自动中断任务。
配置、浏览器资料、Docker 卷和本地账户信息不随源码分发。不要将个人运行数据提交到仓库。

## 地区补丁（Antigravity-Patcher）

工作台接入 CBQZOVO/Antigravity-Patcher 的本地等长字节补丁，绕过客户端的地区资格检查，只改本机判定，不改网络、凭据或账号会话。分两个层级：

- **全局补丁**：「地区补丁」卡片，作用于本机 `%LOCALAPPDATA%/AIHubLite/tools/agy.exe`，一键开/关。
- **按账号补丁**：每个账号卡片底部的「补丁 · 开启/关闭」，作用于该账号独立 Docker 卷 `aihub-agy-home-{n}` 内的 `/home/coach/.local/bin/agy`。每个账号互不干扰，开关只影响所选环境，下次在该环境打开终端生效。

补丁把二进制里的 `ineligible` 等长替换为 `inexigible`（29 处，文件大小不变），可随时反向还原。脚本 `tools/ag_patch_slot.sh` 在容器内以只读方式注入、执行时拷到 `/tmp`，不改动脚本本身。CLI 自动更新会覆盖补丁；需要防止覆盖时，在对应环境设置 `AGY_CLI_DISABLE_AUTO_UPDATE=1` 后重新打补丁。服务端地区/IP 风控不受本地补丁影响。

## 测试

安装 Python Playwright 与 Edge。以下测试使用模拟账号，不需要实际授权。

    python -X utf8 test_cache28.py
    python -X utf8 test_workbench.py
    python -X utf8 test_gem_profiles.py
    cargo test --locked ag_isolation

终端前端包含 xterm.js 和 addon-fit，许可见 ui/xterm.LICENSE 与 ui/fit.LICENSE。Token 格式化逻辑参照 CC Switch。平台图标仅用于标明所支持的工具。

## Windows 工作目录

在 Antigravity 卡片点「选目录」或顶部「工作目录」，使用系统对话框选择项目子目录，勾选环境后保存。默认只读。需要新建或修改文件时，勾选允许读写。只读不阻止项目内容被 CLI 读取，避免选中敏感文件。读写时容器内的删除也会影响 Windows。不要让多个终端同时修改同一个文件。
配置保存在 %LOCALAPPDATA%/AIHubLite/workspaces.json，仅影响下一次启动的内嵌和外部独立终端。没选目录时保留 /home/coach/project。选择后用 /workspace 访问宿主机目录，原有卷不会被覆盖。可多选共享，也可分开为各环境设置不同权限。解除挂载后请关闭旧终端，重新打开生效。已运行的容器不会被强制更改。暂不支持 UNC、盘符根目录、含逗号的路径。若选择的目录变动或失效，重新选择或解除挂载。
使用本机已有 aihub-agy:017 镜像时，可运行 cargo test --locked mount_roundtrip 测试中文临时目录的读写和只读权限。
