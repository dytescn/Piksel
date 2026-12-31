# Piksel

> Co-Design Software —— Funxdata 桌面应用体系的桌面外壳。

Piksel 是一个用 Rust 编写的轻量桌面容器：它只负责**原生窗口、WebView、进程托管与更新调度**，不实现业务界面。启动后，Piksel 会拉起本地服务 `cyctron`，再把 WebView 指向 `http://127.0.0.1:44944`，由 Web 层（`init`、`pages`、`stylesheet` 等）渲染全部界面。

## 在整体架构中的位置

```text
用户双击 piksel.exe
        │
        ├─ 单实例文件锁（run.pid）
        ├─ 全局 dytes 检测（缺失时提示安装）
        ├─ dytes update --gui               图形化检查并安装更新（PATH 中的全局命令）
        ├─ cyctron start                    启动本地服务 127.0.0.1:44944
        └─ 原生窗口 + WebView ──────────────▶ Web UI
        │
退出时：终止 cyctron 子进程，清理 run.pid
```

| 组件 | 角色 |
| --- | --- |
| **Piksel** | 桌面外壳：窗口、WebView、单实例、更新与 `cyctron` 生命周期 |
| [cyctron](https://github.com/funxdata/cyctron) | 本地服务与运行时，监听 `127.0.0.1:44944` |
| [dytes](https://github.com/dytescn/dytes) | 全局安装 / 更新 / 发布工具链；Piksel 调用 PATH 中的 `dytes update --gui`，不再作为包依赖 |
| [init](https://github.com/dytescn/init) 等 Web 包 | 前端初始化与界面，由 WebView 加载 |

## 主要能力

- **原生窗口 + WebView**：基于 `winit` + `wry`，Windows / macOS / Linux 共用一套窗口与尺寸同步逻辑。
- **单实例运行**：对可执行文件目录下的 `run.pid` 加独占文件锁（Unix `flock`、Windows 独占共享模式），进程退出时由系统自动释放；不支持文件锁的文件系统回退到 PID 存活检测，避免 PID 复用时误判。
- **启动自更新**：启动时在后台执行全局 `dytes update --check`，仅当确有更新时才打开 `dytes update --gui` 图形窗口；依赖已最新时不再每次启动弹窗。更新完成后若自身可执行文件被替换，Piksel 会清理 `cyctron` 并自动重启以加载新版本。
- **dytes 缺失提示**：启动时检测 PATH 中的全局 `dytes`，未安装则弹出原生提示框，用户确认后执行官方脚本（macOS / Linux 为 `curl -fsSL https://www.dytes.cn/install.sh | sh`，Windows 为 `irm https://www.dytes.cn/install.ps1 | iex`）。
- **服务托管**：以子进程方式运行 `cyctron start`；Windows 下不弹出控制台窗口，主进程退出时终止并回收该子进程。
- **注入桌面标识**：向页面注入 `window.Piksel_DESKTOP = true`，Web 层可据此启用桌面端行为。
- **跨平台适配**：Linux 启动时经 `platform::init()` 注册 X11 错误钩子，吞掉 webkit 与 winit 共用 GLX 时产生的 `GLXBadWindow`(170)，避免 `Failed to focus input context` panic；初始化 GTK 并在事件循环中泵送 GTK 事件，避免 WebView 闪烁；`SIGINT` / `SIGTERM` / Windows 控制台事件通过 `EventLoopProxy` 投递到事件循环，能走正常的退出清理路径；panic 时由 panic hook 兜底终止 cyctron、删除 `run.pid`。
- **生产配置**：不启用 WebView devtools；页面开发与调试在独立的开发应用中进行。

## 目录结构

```text
Piksel/
├── src/
│   ├── main.rs                 # 入口：单实例、事件循环、cyctron 启停
│   ├── core/
│   │   ├── app.rs              # 窗口/WebView 生命周期与 resize 同步
│   │   ├── dytes.rs            # 全局 dytes 定位、启动更新与缺失时的安装提示
│   │   ├── paths.rs            # 运行时路径：可执行文件目录、run.pid、同级可执行文件
│   │   └── pid.rs              # PidManager：单实例锁与 cyctron 托管
│   ├── application/
│   │   ├── browser.rs          # 创建 WebView（URL、注入脚本）
│   │   └── vindu.rs            # 窗口创建入口（转交 platform）
│   ├── platform/              # 平台初始化（platform::init）、窗口与原生提示框
│   │   ├── windows.rs          # Windows 窗口（800×600）与 MessageBox 提示框
│   │   ├── macos.rs            # macOS 窗口（1280×800）与 osascript 提示框
│   │   └── linux.rs            # Linux 窗口（800×600）、GTK 提示框与 X11 错误钩子
│   └── utils/
│       └── ip.rs               # 本机 IPv4 查询（预留工具）
├── icons/                      # Windows 图标资源
├── dytes.json                  # 包描述、依赖与发布导出配置
├── build.rs                    # Windows 图标资源编译
├── Cargo.toml
└── example/                    # 本地运行示例（已被 .gitignore 排除）
```

> 早期用于下载页的 `load_pages/`（Deno + TypeScript 实现的静态页面）已移除，本仓库现在只保留桌面外壳本身。

## 构建

环境要求：

- Rust（edition 2021，建议使用较新的 stable 工具链）
- **Windows**：WebView2 运行时
- **Linux**：GTK3 与 WebKit2GTK 开发包，以及 `pkg-config`

```bash
cargo build --release
```

产物位于 `target/release/piksel.exe`（Windows）或 `target/release/piksel`（macOS / Linux）。

## 运行

Piksel 在与**可执行文件同级**的目录中查找 `cyctron`（找不到时回退到当前工作目录，便于开发），因此可以从任意工作目录、桌面快捷方式或开机自启启动；`dytes` 则使用 **PATH 中的全局命令**（尚未安装时，启动会提示并可选地执行官方安装脚本）。首页 HTML 由 cyctron 内置返回，不再需要 `index.html` 文件。典型目录：

```text
piksel/
├── piksel.exe / piksel
├── cyctron.exe / cyctron
└── run.pid                  # 运行时自动生成（固定在可执行文件目录）
```

直接执行 `piksel.exe` 即可；首次运行前请确认 `cyctron` 可用，否则窗口虽会打开，但页面无法加载。推荐的完整安装 / 更新 / 发布流程请参考 `dytes_sys_operations` 中的相关文档。

`example/` 目录保存了一套可运行的本地示例（含 `cyctron` 与 Web 资源），但不纳入版本控制。

## 配置：dytes.json

`dytes.json` 描述包的身份、版本、依赖与发布产物：

```json
{
  "name": "piksel",
  "version": "1.1.43",
  "type": "core",
  "dependencies-core": { "cyctron": "1.0.24" },
  "dependencies-sys": { "chatllm": "?0.2.9", "ostfil": "?1.0.5", "database": "?1.0.6", "sysinfo": "?0.1.3" },
  "dependencies-web": { "init": "1.0.26", "pages": "?1.0.2", "stylesheet": "?1.2.8", "chat_ui": "?1.0.20", "setting": "?1.0.16" },
  "exports": {
    "./target/release/piksel.exe": "piksel.exe"
  },
  "auto_update": true
}
```

- `type`：Piksel 作为 `core` 包发布，发布路径为 `core/piksel/...`；仍使用 `app/` 路径的旧客户端需要 dytes 侧的兼容迁移。
- `dependencies-core` / `dependencies-sys` / `dependencies-web`：安装时由 `dytes` 解析并拉取；Piksel 只把 `cyctron`、`init` 作为强制依赖，其余以 `?` 标记为可选依赖（缺失时只提示、不阻塞启动）。
- `dytes` 自身不是 Piksel 的依赖：它作为全局工具从 PATH 调用，因此不写入 `dependencies-*`。
- `exports`：发布时把构建产物映射到包内路径。
- `auto_update`：允许 `dytes update --gui` 在启动时自动检查更新。

## 发布

发布由 [`.github/workflows/release.yml`](.github/workflows/release.yml) 统一完成，**只在打 tag 或手动触发时运行**，日常提交不会触发构建。

```bash
# 先同时升级 Cargo.toml 与 dytes.json 的 version，再打同名 tag
git tag v1.1.43
git push origin v1.1.43

# 或手动重跑：GitHub → Actions → Release Piksel → Run workflow
```

流程：

1. `build` 矩阵并行构建 Windows / macOS / Linux，产物作为 GitHub Actions artifact 暂存。
2. `publish` 矩阵在三个平台全部构建成功后，按平台串行调用 [`dytescn/dytes`](https://github.com/dytescn/dytes) Action 执行 `dytes publish`，上传产物、`dytes.json` 与 `packages.json` 到 `core/piksel/...`（使用 dytes 内置的官方 S3 凭据，不再需要 `UPYUN_*` secrets）。

构建前会校验：

- `Cargo.toml` 与 `dytes.json` 的 `version` 必须一致；
- tag 发布时，tag 名必须是 `v` + 版本号（如 `v1.1.43`）。

> 发版前务必**同时**更新 `Cargo.toml` 与 `dytes.json` 中的 `version`；仅替换二进制而不升版本，`dytes` 会认为“已是最新”而跳过更新。

## 许可证

[MIT](./LICENSE) © 2025 Funxdata
