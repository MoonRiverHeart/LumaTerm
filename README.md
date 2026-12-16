# LumaTerm

[![Desktop](https://github.com/MoonRiverHeart/LumaTerm/actions/workflows/desktop.yml/badge.svg)](https://github.com/MoonRiverHeart/LumaTerm/actions/workflows/desktop.yml)

LumaTerm 把 SSH、Telnet 和本地终端放在同一个原生桌面窗口里。左侧切换会话，右侧可在实时终端、命令日志和 SSH 文件视图间切换。界面由 [Luma UI](https://github.com/MoonRiverHeart/luma-ui) 绘制，Rust 直接管理终端和网络连接。

![LumaTerm 工作区](docs/workspace.png)

截图中的输出和 DSH 样式事件使用离线测试数据。

当前是 2.0 预览版。[Actions 构建](https://github.com/MoonRiverHeart/LumaTerm/actions/workflows/desktop.yml)提供各平台的可执行文件。旧版 DebugInSSH 的网页、PWA、Tauri 和本地桥接服务保存在 [v1.2.5](https://github.com/MoonRiverHeart/LumaTerm/tree/v1.2.5)，主线只维护原生桌面端。

## 启动

使用稳定版 Rust。Linux 需要 C 工具链、pkg-config、OpenSSL 和 zlib 开发包，运行时使用 X11 或 Wayland。建议安装 Noto Sans CJK SC 和等宽字体。Windows 使用 MSVC 工具链，macOS 使用 Xcode 命令行工具。

```sh
cargo run --locked --release
cargo run --locked --release -- --local
```

第二条命令直接打开本地终端。默认使用系统 Shell，Windows 优先使用 PowerShell 7。可以用环境变量 `LUMATERM_SHELL` 指定可执行文件。

## 使用

- **连接**　可保存主机、分组、收藏状态、端口、编码和认证方式。SSH 支持密码、私钥与 SSH Agent。首次连接请核对 SHA256 指纹，密钥变化会停止认证。可选的密码记忆依赖系统钥匙串，Linux 使用 Secret Service。Telnet 在终端里登录，明文传输，仅适合可信网络。
- **终端**　点击终端后按键直接传给当前会话，适合密码提示、交互程序和全屏编辑器。支持 ANSI 颜色、窗口同步、滚轮回看和拖选复制。用 Ctrl + C 中断当前任务。
- **命令栏**　在下方输入可复用命令。↑ ↓ 选择，Tab 补全，Enter 执行，Esc 返回终端。输入片段可以查找历史与快捷命令。直接键入终端的内容不写进应用的命令历史。命令栏以空格开头可跳过历史，仍会显示在本次会话日志里。退出码和耗时取决于 Shell 的 OSC 133 / 633 完成标记。
- **日志**　按命令分组、折叠和定位，支持文本、正则、级别和仅匹配行筛选。可复制、暂存或导出筛选结果。实时区缓存最近 5,000 行日志和 3,000 行终端回滚。超长命令仍保留标题。开启归档时，可以从时间线点击「查看全部命令」，回看实时区之前的输出。
- **时间线**　日志右侧按时间显示命令。悬停预览时间和命令，移开即收起。单击节点可以定位、展开并高亮整组输出。键盘 ↑ ↓ 切换预览，Enter 确认定位。若目标被筛选隐藏，跳转后点击「恢复筛选」回到之前的查询。切换会话和视图时的短过渡可以在偏好设置中关闭。
- **文件**　SSH 会话通过单独校验指纹的 SFTP 连接浏览本地和远端目录。点击上传或下载，把单个文件加入队列并传输到另一栏的当前目录。保留同名文件。暂不支持目录递归、断点续传、FTP、代理和跳板机。

### 查找与回看

- [快速切换](docs/switcher.png) 可从侧栏放大镜或 Ctrl + Shift + P 打开。输入空格分隔的关键词，按主机、用户名、分组或协议缩小范围。↑ ↓ 选择，Enter 打开，Esc 取消。重名会话带编号，侧栏数字表示后台新增的日志行数。
- [日志查找](docs/search.png) 支持按匹配行循环定位。在搜索框中按 Enter 前进、Shift + Enter 后退。点击「仅匹配行」可隐藏上下文。向上滚动后，新增日志不会改变当前阅读位置。点击「最新」恢复跟随。
- 归档查询与实时日志分开。在归档页使用 Ctrl + Shift + F，输入关键字后按回车。翻看旧页时依据已有记录定位，持续到达的新行不会把下一页的起点挤偏。点击「最新」读取新记录。

| 操作 | 快捷键 |
| --- | --- |
| 新建连接 / 本地终端 | Ctrl + Shift + N / T |
| 打开快速切换 | Ctrl + Shift + P |
| 切换会话 | Ctrl + Tab / Ctrl + Shift + Tab |
| 聚焦命令栏 / 搜索日志 | Ctrl + Shift + K / F |
| 查找下一处 / 上一处匹配行 | F3 / Shift + F3 |
| 日志翻页 / 页首 / 恢复跟随 | Page Up、Page Down / Home / End |
| 复制选区 / 粘贴 | Ctrl + Shift + C / V |
| 关闭当前会话 | Ctrl + Shift + W |

## 终端归档

默认开启自动归档。左侧「终端归档」按会话列出记录，日志工具栏的「归档」直接打开当前会话。用关键词搜索全部文本，或点击「仅命令」再点一条命令查看后续内容。每次读取 200 条，查看旧记录时可以翻页。清屏、断开、退出不会清理归档。没有自动到期时间或总行数上限，可用空间受磁盘和 SQLite 容量限制。

**请留意敏感数据。** 输出、命令栏提交的命令、终端回显均以明文保存在应用配置目录的 `sessions.sqlite3`，与配置 JSON 分开存放。键盘输入事件和 SSH 认证参数不会直接写入归档，但服务器回显的密码、令牌、文件内容仍可能出现。行首空格只跳过命令历史。需要临时保密时，先在「终端归档」关闭自动保存。可以删除已关闭会话的单条归档。关闭或删除不会清理另行保存的命令历史、暂存内容和导出文件。

- 「导出全文」按时间顺序写出可读日志，包含命令、渲染完成的普通行和最后的未换行文本。
- 「原始字节」保留接收的原始终端流，包括屏幕重绘和控制序列，供离线核对。不要将不可信原始数据直接送回终端。全屏程序、超出屏幕高度的单行或被光标覆盖的中间状态以原始流为准。
- Linux 配置通常位于 `~/.config/lumaterm/`。若出现归档写入失败提示，请检查剩余空间和目录权限。

## 原位 AI 美化

在偏好设置中启用 DSH 并指定已配置的可执行文件。打开日志，选中命令并展开，点击「AI 美化」。预览会固定所选命令的当前筛选结果，后续输出不会加入请求。核对内容，填写可选的排版要求，再点击「发送美化」。默认关闭，应用不会自动发送日志。DSH 的模型服务和记录保留方式由本机 DSH 配置决定。

[查看发送前的预览](docs/preview.png)

程序调用 `dsh headless --permission-mode read-only --json -`，以标准输入传入选中的输出，每次最多 500 行、64 KiB。每次收到有效的行号和样式，Luma UI 即可更新对应行。具体刷新粒度取决于 DSH 返回事件的频率。标题、状态标记、键值表格和代码样式由本机绘制。模型不能替换原文或插入 HTML、脚本及任意组件。可随时停止、切回原文或导出纯文本。

## 配置迁移

在 v1.2.5 中导出个人配置，在新版本「偏好设置 → 导入配置」选择 JSON。导入会替换已有个人配置并清除已记住的密码，建议先导出备份。导入跳过 FTP，包含代理或跳板机的配置会被拒绝，避免意外直连。凭据、信任记录、AI 启用状态及 DSH 路径不随文件导入。配置以 JSON 存储在平台的应用配置目录中。历史和暂存内容含明文，请妥善保管。

## 开发与验证

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

测试包含跨重启的归档、分页和逐字节导出、时间线定位、本地 PTY、回环 Telnet、VT 重绘、配置导入、Luma UI 表单、命令联想和离线 DSH 事件。真实 SSH 测试默认跳过，只连接 127.0.0.1。使用临时 OpenSSH 服务、可写的本机临时目录和一次性密钥，设置 `TEST_PORT`、`TEST_USER`、`TEST_KEY` 后执行 `cargo test loopback_ssh -- --ignored`。

[MIT License](LICENSE)
