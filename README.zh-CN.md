<div align="center">

<a href="docs/brand/assets/logos/omera-primary-on-dark.svg#gh-dark-mode-only"><img alt="Omera" src="docs/brand/assets/logos/omera-primary-on-dark.svg" width="320"></a>
<a href="docs/brand/assets/logos/omera-primary.svg#gh-light-mode-only"><img alt="Omera" src="docs/brand/assets/logos/omera-primary.svg" width="320"></a>

**面向 AI 生成图像的本地资产管理与提示词工作台。**

Omera 为自己硬盘上的十万张以上生成图像建立索引，读出每个文件里的提示词与参数，并把工作流交还给 ComfyUI 或 WebUI。默认离线运行，Apache-2.0。

**[English](README.md)** | **[简体中文](README.zh-CN.md)** | **[繁體中文](README.zh-TW.md)** | **[日本語](README.ja.md)** | **[官方网站](https://omera.cuevell.com/)**

<br/>

<a href="https://github.com/BerryUIKI/Omera/stargazers"><img src="https://img.shields.io/github/stars/BerryUIKI/Omera?style=social" alt="GitHub Stars"></a>&nbsp;&nbsp;
<a href="https://github.com/BerryUIKI/Omera/network/members"><img src="https://img.shields.io/github/forks/BerryUIKI/Omera?style=social" alt="GitHub Forks"></a>&nbsp;&nbsp;
<a href="https://github.com/BerryUIKI/Omera/issues"><img src="https://img.shields.io/github/issues/BerryUIKI/Omera?style=social&logo=github" alt="GitHub Issues"></a>

<br/>

[![Release](https://img.shields.io/github/v/release/BerryUIKI/Omera?display_name=tag&style=flat-square&labelColor=18181D&color=33333D&label=release)](https://github.com/BerryUIKI/Omera/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/BerryUIKI/Omera/total?style=flat-square&labelColor=18181D&color=33333D&label=downloads)](https://github.com/BerryUIKI/Omera/releases)
[![License](https://img.shields.io/badge/license-Apache--2.0-33333D?style=flat-square&labelColor=18181D)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-33333D?style=flat-square&labelColor=18181D)](#downloads)

[![Tauri 2](https://img.shields.io/badge/Tauri-2-33333D?style=flat-square&labelColor=18181D)](https://tauri.app)
[![Rust](https://img.shields.io/badge/Rust-1.75%2B-33333D?style=flat-square&labelColor=18181D)](https://www.rust-lang.org)
[![Vue 3](https://img.shields.io/badge/Vue-3-33333D?style=flat-square&labelColor=18181D)](https://vuejs.org)
[![SQLite](https://img.shields.io/badge/SQLite-WAL-33333D?style=flat-square&labelColor=18181D)](https://sqlite.org)

</div>

<a href="docs/screenshots/studio_dark.svg#gh-dark-mode-only"><img alt="Omera 窗口：左侧图库导航，中间虚拟画廊中一张卡片带有青色选中环，右侧检查器显示该图像的提示词、模型、采样器、步数、CFG 与种子。" src="docs/screenshots/studio_dark.svg" width="100%"></a>
<a href="docs/screenshots/studio_light.svg#gh-light-mode-only"><img alt="Omera 窗口：左侧图库导航，中间虚拟画廊中一张卡片带有青色选中环，右侧检查器显示该图像的提示词、模型、采样器、步数、CFG 与种子。" src="docs/screenshots/studio_light.svg" width="100%"></a>

<sub>运行中应用的真实截图，由 `node scripts/capture-site-shots.mjs` 生成。选中一张卡片，打开一条提示词。</sub>

---

## 快速上手

1. **下载安装** — 从 [GitHub Releases](https://github.com/BerryUIKI/Omera/releases/latest) 获取对应平台的签名安装包并运行。
2. **选择图库** — 把 Omera 指向你的 WebUI、ComfyUI 或 NovelAI 输出目录，作为 *外链*（就地引用、零拷贝）或 *AIGC 管道*（后台自动收割新产出）。
3. **开始浏览** — 首次扫描后数秒内图库即可索引与检索。评分、打标、堆叠、对比与导出都保留原始元数据。

如果 Omera 发现旧的 Berry 媒体库，会先显示预览，等你确认后才导入任何内容。清理旧数据是独立的、需要明确确认的步骤。

---

## 1.1.0 意味着什么

Omera 1.1 是 CLI 与 MCP 版本：完整的 CLI/MCP RFC 以独立的 `omera-cli` 二进制和 stdio MCP 服务器发布，直接打开与桌面应用相同的图库，同时带来桌面端一致性、操作恢复、丢失媒体相册与 SigLIP 2 语义搜索。

- **面向代理的 CLI 与 MCP。** `omera-cli` 直接打开 `omera.db` 供脚本使用（`--json`、稳定退出码），`omera-cli mcp` 通过 Model Context Protocol 以最小权限提供图库访问。详见 [docs/CLI.md](docs/CLI.md)。
- **桌面端一致性与恢复。** 应用无需重启即可感知 CLI/MCP 的外部写入；文件操作记录日志，被中断的移动、复制或回收可以恢复。
- **丢失媒体相册。** 磁盘上消失的文件会保留评分、标签、相册与备注，进入保留相册，文件返回后自动恢复。
- **SigLIP 2 语义搜索。** 在应用内下载并校验 SigLIP 2；语义结果跟随当前文件夹、相册、标签或收件箱，并以真实总数分页。

1.0 视觉规范——唯一的 token 层、唯一一套手绘图标、青色代表动作与琥珀色代表留存、Windows x64 / macOS Apple Silicon / Linux x64 签名安装包——保持不变。数据库会在首次启动时从 v21 自动升级到 v30。[完整更新日志 →](CHANGELOG.md)

---

## 核心特性

### 面向大图库的画廊

- **基于 SQLite 的虚拟网格。** 五万张图像 143.55 毫秒即可操作，快速拖动滚动条期间主线程没有长任务。
- **稳定的密度。** 调整窗口时卡片宽度保持不变，网格增加或减少列数而不是拉伸图像。
- **网格、瀑布流、表格。** 混合比例的瀑布流、缩略图式的方阵、以及带元数据列的表格视图。缩略图可在 130–360 px 之间缩放。
- **灯箱。** 按 `Space` 或 `Enter` 打开全屏查看器，滚轮缩放、平移与键盘导航。
- **分面筛选。** 按评分、彩色标签、画册、文件夹、媒体类型、时长、帧率与运动评分筛选。

### 提示词与参数还原

正向与负向提示词、模型、哈希、采样器、步数、CFG、种子、尺寸与完整工作流 JSON 都从文件本身读取。

| 平台 | 来源 |
|:---|:---|
| **AUTOMATIC1111 / SD.Next / Forge** | PNG `tEXt`/`iTXt` parameters、WebP EXIF |
| **ComfyUI** | Prompt 与 Workflow 图 JSON、LoRA Loader 识别 |
| **NovelAI** | Comment 与 Description 签名 |
| **Fooocus / Fooocus-MRE** | 参数解析与基础模型识别 |
| **InvokeAI / EasyDiffusion** | 内嵌元数据与 JSON 附属文件 |
| **Flux.1 / SD3.5** | A1111/Forge guidance 字段、ComfyUI 双文本编码器提示词 |
| **附属文件** | `.txt` 伴随元数据 |

容器格式：PNG · JPG/JPEG · WebP · AVIF · MP4 · WebM。

### 把工作流送回 ComfyUI

- **拖到 ComfyUI。** 将卡片拖到 ComfyUI 画布上，节点图由该图像自身的元数据重建。
- **拖到 WebUI。** 拖进 PNG Info，所有生成参数以同样方式还原。
- **从检查器发送。** 打开的图像上有一个按钮，无需离开键盘即可完成同样的事。

### 堆叠、标签与智能文件夹

- **连拍堆叠。** 提示词相近的连续生成会折叠为扑克牌式堆叠，可指定封面、区间选择与一键平铺。
- **对比。** 多张图像同步平移与缩放，并给出像素级的参数差异。
- **文件夹标签。** 标签可以挂在文件夹上并按需继承，嵌套路径上的标签只会应用一次。
- **智能文件夹。** 保存下来的查询，侧边栏实时显示数量；规则失效时该文件夹会显示错误状态，而不是悄悄变空。
- **收件箱。** 导入、拖入或采集时没有指定目标的条目会被收进收件箱，而不是被拒绝。

### 在本机运行的搜索

- **CLIP 与 SigLIP。** 通过本地 ONNX 向量做语义搜索，中间没有服务端。
- **WD14 自动打标。** Danbooru 风格标签，带置信度阈值，全部在端侧完成。
- **相似度搜索。** 从任意一张图出发，找到构图相近的作品。
- **LoRA 词库。** 扫描本地权重、读取训练标签与触发词、合并 Civitai 训练词，并按正确的权重语法插入。
- **提示词洞察。** 统计词条频次并与平均评分关联。
- **模型管理。** 按哈希进行 Civitai 查询、本地缓存预览卡与版本更新标记。

<a href="docs/screenshots/models_dark.svg#gh-dark-mode-only"><img alt="覆盖在工作室之上的模型管理对话框：Checkpoint 行带有哈希、缓存下来的 Civitai 标题与一个更新标记。" src="docs/screenshots/models_dark.svg" width="100%"></a>
<a href="docs/screenshots/models_light.svg#gh-light-mode-only"><img alt="覆盖在工作室之上的模型管理对话框：Checkpoint 行带有哈希、缓存下来的 Civitai 标题与一个更新标记。" src="docs/screenshots/models_light.svg" width="100%"></a>

<sub>Checkpoint 目录。哈希标记是只读事实；已发布新版本是这一屏上唯一的琥珀色标记。</sub>

### 备份与导出

- **S3 / WebDAV 快照备份。** 通过热 `VACUUM INTO` 将快照传到 AWS S3、Cloudflare R2、MinIO、Backblaze B2 与 WebDAV，带 schema 校验与回滚保护。
- **增量媒体镜像（单向媒体上传）。** 把图库媒体以单向上传方式镜像到 S3、WebDAV 与网络路径，支持文件大小与 SHA-256 变更检测、令牌桶限速、试运行模拟与可取消的多线程。远端拉回本地、ETag 差异核对与双向同步规划中，本版本保持单向上传。
- **批量导出。** 多线程 WebP/JPEG/PNG 转换，四档隐私元数据剥离与文件名模板。
- **HTML 作品集。** 导出零依赖的独立 `index.html`，内置响应式画廊、灯箱、提示词检查器与即时筛选。

### 国际化与更新

- **七种语言。** English · 简体中文 · 繁體中文 · 日本語 · Deutsch · Français · Español，默认跟随系统语言。
- **签名更新器。** `帮助 → 检查更新…` 下载的安装包会在运行前校验签名。

---

## 性能

画廊在文件系统核对开始之前就从已索引的数据库渲染。

| 指标 | 1 千张 | 1 万张 | 5 万张 |
|:---|:---:|:---:|:---:|
| 首次可用画廊时间（数据库已热） | **4.48 毫秒** | **23.65 毫秒** | **143.55 毫秒** |
| 快速拖动滚动条期间主线程长任务（> 50 毫秒） | **0** | **0** | **0** |
| 缩略图清单导入 | — | — | **3.26 秒**（每秒 15,300 个文件） |

- **O(1) 键集游标分页。** 五十万条以上资产每页不到 1 毫秒，比 `OFFSET` 快 84 倍。
- **帧合并滚动。** 每个 `requestAnimationFrame` 最多一次响应式更新。
- **逐列二分查找。** 瀑布流可见性由二分查找计算，而不是全库扫描。
- **按需生成缩略图。** 可见图像优先解码；预读只在滚动停止后开始。
- **目录指纹校验。** 父目录 `mtime` 检查在重新扫描时带来本地 2.5 倍、网络 5.6 倍的提速。

[性能架构与基准 →](docs/PERFORMANCE.md)

---

## 架构分层

<a href="docs/screenshots/architecture_dark.svg#gh-dark-mode-only"><img alt="Omera 架构：Vue 3 前端经 Tauri IPC 连接只做适配的 omera 应用外壳、六个 Rust crate，以及 SQLite、资源协议、文件监听、Civitai、发布与云备份等外部服务。" src="docs/screenshots/architecture_dark.svg" width="100%"></a>
<a href="docs/screenshots/architecture_light.svg#gh-light-mode-only"><img alt="Omera 架构：Vue 3 前端经 Tauri IPC 连接只做适配的 omera 应用外壳、六个 Rust crate，以及 SQLite、资源协议、文件监听、Civitai、发布与云备份等外部服务。" src="docs/screenshots/architecture_light.svg" width="100%"></a>

Tauri 2 · Rust（2021）· Vue 3.5 · TypeScript 5.6 · Vite 6 · SQLite（WAL）· Rayon · ONNX Runtime。

外壳只做适配：校验输入、按需加锁、调用 crate、返回 Serde 值。业务逻辑在六个 crate 里；网络、解码与推理工作期间不会持有共享锁。

---

## 常用快捷键

| 快捷键 | 动作 | 快捷键 | 动作 |
|:---|:---|:---|:---|
| `Space` / `Enter` | 打开或关闭灯箱 | `0` – `5` | 设置星级（0 为清除） |
| `F` | 切换收藏 | `B` | 显示/隐藏侧边栏 |
| `I` | 显示/隐藏检查器 | `/` 或 `Ctrl+F` | 聚焦搜索框 |
| `Ctrl+A` | 选中已加载项 | `Esc` | 清除选择或关闭弹窗 |
| `Ctrl+O` | 文件夹向导 | `Ctrl+,` | 设置 |
| `Ctrl+G` | 合并堆叠 | `Ctrl+Shift+G` | 解散堆叠 |
| `Alt+S` | 设置堆叠封面 | `C` | 并排对比 |
| `Delete` | 移入回收站 | `?` | 快捷键说明 |

所有操作都能只用键盘完成，没有只能拖拽的步骤。

---

<a id="downloads"></a>

## 下载安装

前往 **[GitHub Releases](https://github.com/BerryUIKI/Omera/releases/latest)** 获取。每个安装包旁都有对应的 `.minisig` 签名。

| 平台 | 架构 | 格式 | 文件名 |
|:---|:---|:---|:---|
| **Windows** | x86_64 | MSI | `Omera_<version>_x64_en-US.msi` |
| **Windows** | x86_64 | NSIS 安装包 | `Omera_<version>_x64-setup.exe` |
| **macOS** | Apple Silicon (arm64) | DMG | `Omera_<version>_aarch64.dmg` |
| **macOS** | Apple Silicon (arm64) | 应用包 | `Omera_aarch64.app.tar.gz` |
| **Linux** | x86_64 | AppImage | `Omera_<version>_amd64.AppImage` |
| **Linux** | x86_64 | Debian | `Omera_<version>_amd64.deb` |
| **Linux** | x86_64 | RPM | `Omera-<version>-1.x86_64.rpm` |
| **浏览器** | Chrome / Edge | 扩展 | `omera-capture-<version>.zip` |
| **Windows** | x86_64 | CLI | `omera-cli-<version>-windows-x64.zip` |
| **macOS** | Apple Silicon (arm64) | CLI | `omera-cli-<version>-macos-aarch64.zip` |
| **Linux** | x86_64 | CLI | `omera-cli-<version>-linux-x64.zip` |

当前矩阵覆盖 Windows x64、macOS Apple Silicon 与 Linux x64。不提供 Intel macOS 版本与便携 ZIP。采集扩展与安装包分开打包，并保留自己的 manifest 版本号。`omera-cli` 压缩包包含 CLI 二进制与 `LICENSE`，使用与安装包相同的 `.minisig` 密钥签名，桌面安装包不捆绑它；各平台的 MCP 配置路径见 [docs/CLI.md](docs/CLI.md#release-archives)。

---

## 源码构建指南

**环境准备：** Node.js 18+ 与 pnpm、通过 [rustup](https://rustup.rs/) 安装的 Rust 1.75+，以及平台工具链 —— Windows 上的 MSVC Build Tools、macOS 上的 Xcode 命令行工具、Linux 上的 `libwebkit2gtk-4.1-dev`。

```bash
git clone https://github.com/BerryUIKI/Omera.git
cd Omera

pnpm install          # 安装前端依赖
pnpm dev:desktop      # 开发模式，支持热重载
pnpm tauri build      # 打包正式版 → src-tauri/target/release/bundle/
```

编译 `src-tauri` 之前 `dist/` 必须存在：`tauri::generate_context!` 会在编译期嵌入 `frontendDist`。

<details>
<summary>官网与截图工具</summary>

```bash
pnpm dev                                  # Vite 运行在 http://localhost:1420
node scripts/capture-site-shots.mjs       # 生成本 README 使用的截图
node scripts/generate-readme-diagrams.mjs # 生成上面两张示意图
```

官网位于 [BerryUIKI/Omera-Website](https://github.com/BerryUIKI/Omera-Website)，地址为 <https://omera.cuevell.com/>。它是与应用共用 token 层的纯 HTML 与 CSS：其中的 `assets/tokens.css` 是 `src/design-tokens/tokens.css` 的逐字节副本，`assets/site.css` 里的每条规则都只通过 `--om-*` 变量取值。字体为自托管 WOFF2 —— 没有任何 CDN 请求，否则会与离线承诺自相矛盾。

</details>

---

## 开发路线图

<a href="docs/screenshots/roadmap_status_dark.svg#gh-dark-mode-only"><img alt="1.1.1 之后的 Omera 路线图：二十个里程碑已完成，两个进行中。里程碑 25 在 main 上加入桌面端多库切换；reference to generation 顺延到 1.0 之后。" src="docs/screenshots/roadmap_status_dark.svg" width="100%"></a>
<a href="docs/screenshots/roadmap_status_light.svg#gh-light-mode-only"><img alt="1.1.1 之后的 Omera 路线图：二十个里程碑已完成，两个进行中。里程碑 25 在 main 上加入桌面端多库切换；reference to generation 顺延到 1.0 之后。" src="docs/screenshots/roadmap_status_light.svg" width="100%"></a>

**已发布。** 1.1.1，2026-12-26（macOS 原生窗口边框）。1.1.0 于 2026-12-25 发布（CLI 与 MCP 访问，里程碑 24），1.0.0 于 2026-12-13 发布。

**已在 `main`，尚未发布。** 里程碑 25，桌面端多库切换：列出、创建、注册、切换和移除图库，并按图库隔离缩略图、备份与云端状态。

**仍在进行。** 里程碑 15（视频）代码已完成，等待真实素材验证；里程碑 17（ComfyUI 工作室）还有管线深度待补。

**接下来。** 里程碑 26 是单写者团队工作流（远程根目录、只读链接文件夹、`omera-cli` 发布资产、可移植清单中的整理字段）；里程碑 27 是远期的团队工作室账号与权限。里程碑 18 与 19（局域网 Web 伴侣、色彩分析）与 *reference to generation* 在其后。详见 [TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md](docs/TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md)。

[完整清单 →](docs/ROADMAP.md)

---

## 参与贡献

欢迎提交缺陷报告、功能请求、新的元数据解析器与翻译。

1. 从最新的 `main` 拉出分支，并向 `main` 提交 PR。
2. 阅读 [CONTRIBUTING.md](CONTRIBUTING.md) 与 [AGENTS.md](AGENTS.md)。
3. 交付前对齐 CI：

```bash
pnpm run build
pnpm run test:stack
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## 开源许可证

**[Apache-2.0](LICENSE)**，版权 © 2026 BerryUIKI。

Omera 与它所读取的任何生成工具都没有隶属关系。“Works with ComfyUI” 描述的是一个文件格式读取器，而非合作关系。

---

## 特别致谢

Omera 建立在这些项目之上：

- [Tauri](https://tauri.app) — 轻量跨平台应用外壳
- [Vue.js](https://vuejs.org) — 渐进式 JavaScript 框架
- [Rust](https://www.rust-lang.org) 与 [Rayon](https://github.com/rayon-rs/rayon) — 安全并发
- [rusqlite](https://github.com/rusqlite/rusqlite) — SQLite 绑定
- [ONNX Runtime](https://onnxruntime.ai) — 跨平台推理
- [CLIP](https://github.com/openai/CLIP) 与 [SigLIP](https://arxiv.org/abs/2303.15343) — 视觉语言模型
- [WD14 Tagger](https://huggingface.co/SmilingWolf) — 动漫图像分类
- [Inter](https://rsms.me/inter/) 与 [JetBrains Mono](https://www.jetbrains.com/lp/mono/) — 界面字体，SIL OFL 1.1

---

<div align="center">

**[回到顶部](#omera)**

<a href="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date&theme=dark#gh-dark-mode-only"><img alt="Star 历史" src="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date&theme=dark" width="600"></a>
<a href="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date#gh-light-mode-only"><img alt="Star 历史" src="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date" width="600"></a>

<sub>本地优先 · 无损元数据 · Apache-2.0。</sub>

</div>
