<div align="center">

<a href="docs/brand/assets/logos/omera-primary-on-dark.svg#gh-dark-mode-only"><img alt="Omera" src="docs/brand/assets/logos/omera-primary-on-dark.svg" width="320"></a>
<a href="docs/brand/assets/logos/omera-primary.svg#gh-light-mode-only"><img alt="Omera" src="docs/brand/assets/logos/omera-primary.svg" width="320"></a>

**面向 AI 生成影像的本機資產管理與提示詞工作台。**

Omera 為自己硬碟上的十萬張以上生成影像建立索引，讀出每個檔案裡的提示詞與參數，並把工作流交還給 ComfyUI 或 WebUI。預設離線運作，Apache-2.0。

**[English](README.md)** | **[简体中文](README.zh-CN.md)** | **[繁體中文](README.zh-TW.md)** | **[日本語](README.ja.md)** | **[官方網站](https://omera.cuevell.com/)**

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

<a href="docs/screenshots/studio_dark.svg#gh-dark-mode-only"><img alt="Omera 視窗：左側圖庫導覽，中間虛擬畫廊中一張卡片帶有青色選取環，右側檢查器顯示該影像的提示詞、模型、取樣器、步數、CFG 與種子。" src="docs/screenshots/studio_dark.svg" width="100%"></a>
<a href="docs/screenshots/studio_light.svg#gh-light-mode-only"><img alt="Omera 視窗：左側圖庫導覽，中間虛擬畫廊中一張卡片帶有青色選取環，右側檢查器顯示該影像的提示詞、模型、取樣器、步數、CFG 與種子。" src="docs/screenshots/studio_light.svg" width="100%"></a>

<sub>執行中應用程式的真實截圖，由 `node scripts/capture-site-shots.mjs` 產生。選取一張卡片，開啟一條提示詞。</sub>

---

## 快速上手

1. **下載安裝** — 從 [GitHub Releases](https://github.com/BerryUIKI/Omera/releases/latest) 取得對應平台的簽章安裝包並執行。
2. **選擇圖庫** — 把 Omera 指向你的 WebUI、ComfyUI 或 NovelAI 輸出目錄，作為 *外部連結*（就地引用、零複製）或 *AIGC 管線*（背景自動收割新產出）。
3. **開始瀏覽** — 首次掃描後數秒內圖庫即可索引與檢索。評分、標註、堆疊、對比與匯出都保留原始中繼資料。

如果 Omera 發現舊的 Berry 媒體庫，會先顯示預覽，等你確認後才匯入任何內容。清理舊資料是獨立的、需要明確確認的步驟。

---

## 1.1.0 意味著什麼

Omera 1.1 是 CLI 與 MCP 版本：完整的 CLI/MCP RFC 以獨立的 `omera-cli` 二進位與 stdio MCP 伺服器發佈，直接開啟與桌面應用相同的圖庫，同時帶來桌面端一致性、操作復原、遺失媒體相簿與 SigLIP 2 語意搜尋。

- **面向代理的 CLI 與 MCP。** `omera-cli` 直接開啟 `omera.db` 供指令碼使用（`--json`、穩定結束碼），`omera-cli mcp` 透過 Model Context Protocol 以最小權限提供圖庫存取。詳見 [docs/CLI.md](docs/CLI.md)。
- **桌面端一致性與復原。** 應用程式無需重啟即可感知 CLI/MCP 的外部寫入；檔案操作會記錄日誌，被中斷的移動、複製或回收可以復原。
- **遺失媒體相簿。** 磁碟上消失的檔案會保留評分、標籤、相簿與備註，進入保留相簿，檔案返回後自動復原。
- **SigLIP 2 語意搜尋。** 在應用程式內下載並驗證 SigLIP 2；語意結果跟隨目前資料夾、相簿、標籤或收件匣，並以真實總數分頁。

1.0 視覺規範——唯一的 token 層、唯一一套手繪圖示、青色代表動作與琥珀色代表留存、Windows x64 / macOS Apple Silicon / Linux x64 簽章安裝包——維持不變。資料庫會在首次啟動時從 v21 自動升級到 v30。[完整更新日誌 →](CHANGELOG.md)

---

## 核心特性

### 面向大圖庫的畫廊

- **基於 SQLite 的虛擬網格。** 五萬張影像 143.55 毫秒即可操作，快速拖曳捲軸期間主執行緒沒有長任務。
- **穩定的密度。** 調整視窗時卡片寬度保持不變，網格增加或減少欄數而不是拉伸影像。
- **網格、瀑布流、表格。** 混合比例的瀑布流、縮圖式的方陣，以及帶中繼資料欄的表格檢視。縮圖可在 130–360 px 之間縮放。
- **燈箱。** 按 `Space` 或 `Enter` 開啟全螢幕檢視器，滾輪縮放、平移與鍵盤導覽。
- **分面篩選。** 按評分、彩色標籤、畫冊、資料夾、媒體類型、時長、影格率與運動評分篩選。

### 提示詞與參數還原

正向與負向提示詞、模型、雜湊、取樣器、步數、CFG、種子、尺寸與完整工作流 JSON 都從檔案本身讀取。

| 平台 | 來源 |
|:---|:---|
| **AUTOMATIC1111 / SD.Next / Forge** | PNG `tEXt`/`iTXt` parameters、WebP EXIF |
| **ComfyUI** | Prompt 與 Workflow 圖 JSON、LoRA Loader 識別 |
| **NovelAI** | Comment 與 Description 簽章 |
| **Fooocus / Fooocus-MRE** | 參數解析與基礎模型識別 |
| **InvokeAI / EasyDiffusion** | 內嵌中繼資料與 JSON 附屬檔案 |
| **Flux.1 / SD3.5** | A1111/Forge guidance 欄位、ComfyUI 雙文字編碼器提示詞 |
| **附屬檔案** | `.txt` 伴隨中繼資料 |

容器格式：PNG · JPG/JPEG · WebP · AVIF · MP4 · WebM。

### 把工作流送回 ComfyUI

- **拖到 ComfyUI。** 將卡片拖到 ComfyUI 畫布上，節點圖由該影像自身的中繼資料重建。
- **拖到 WebUI。** 拖進 PNG Info，所有生成參數以同樣方式還原。
- **從檢查器傳送。** 開啟的影像上有一個按鈕，無需離開鍵盤即可完成同樣的事。

### 堆疊、標籤與智慧資料夾

- **連拍堆疊。** 提示詞相近的連續生成會摺疊為撲克牌式堆疊，可指定封面、區間選取與一鍵平鋪。
- **對比。** 多張影像同步平移與縮放，並給出像素級的參數差異。
- **資料夾標籤。** 標籤可以掛在資料夾上並按需繼承，巢狀路徑上的標籤只會套用一次。
- **智慧資料夾。** 儲存下來的查詢，側邊欄即時顯示數量；規則失效時該資料夾會顯示錯誤狀態，而不是悄悄變空。
- **收件匣。** 匯入、拖入或擷取時沒有指定目標的項目會收進收件匣，而不是被拒絕。

### 在本機執行的搜尋

- **CLIP 與 SigLIP。** 透過本機 ONNX 向量做語意搜尋，中間沒有伺服器。
- **WD14 自動標註。** Danbooru 風格標籤，帶信賴度門檻，全部在端側完成。
- **相似度搜尋。** 從任意一張圖出發，找到構圖相近的作品。
- **LoRA 詞庫。** 掃描本機權重、讀取訓練標籤與觸發詞、合併 Civitai 訓練詞，並按正確的權重語法插入。
- **提示詞洞察。** 統計詞條頻次並與平均評分關聯。
- **模型管理。** 按雜湊進行 Civitai 查詢、本機快取預覽卡與版本更新標記。

<a href="docs/screenshots/models_dark.svg#gh-dark-mode-only"><img alt="覆蓋在工作室之上的模型管理對話框：Checkpoint 列帶有雜湊、快取下來的 Civitai 標題與一個更新標記。" src="docs/screenshots/models_dark.svg" width="100%"></a>
<a href="docs/screenshots/models_light.svg#gh-light-mode-only"><img alt="覆蓋在工作室之上的模型管理對話框：Checkpoint 列帶有雜湊、快取下來的 Civitai 標題與一個更新標記。" src="docs/screenshots/models_light.svg" width="100%"></a>

<sub>Checkpoint 目錄。雜湊標記是唯讀事實；已發布新版本是這一幕上唯一的琥珀色標記。</sub>

### 備份與匯出

- **S3 / WebDAV 快照備份。** 透過熱 `VACUUM INTO` 將快照傳到 AWS S3、Cloudflare R2、MinIO、Backblaze B2 與 WebDAV，帶 schema 驗證與回滾保護。
- **增量媒體鏡像（單向媒體上傳）。** 把圖庫媒體以單向上傳方式鏡像到 S3、WebDAV 與網路路徑，支援檔案大小與 SHA-256 變更偵測、權杖桶限速、試跑模擬與可取消的多執行緒。遠端拉回本機、ETag 差異核對與雙向同步規劃中，本版本保持單向上傳。
- **批次匯出。** 多執行緒 WebP/JPEG/PNG 轉換，四段隱私中繼資料剝離與檔名樣板。
- **HTML 作品集。** 匯出零依賴的獨立 `index.html`，內建響應式畫廊、燈箱、提示詞檢查器與即時篩選。

### 國際化與更新

- **七種語言。** English · 简体中文 · 繁體中文 · 日本語 · Deutsch · Français · Español，預設跟隨系統語言。
- **簽章更新器。** `說明 → 檢查更新…` 下載的安裝包會在執行前驗證簽章。

---

## 效能

畫廊在檔案系統核對開始之前就從已索引的資料庫算繪。

| 指標 | 1 千張 | 1 萬張 | 5 萬張 |
|:---|:---:|:---:|:---:|
| 首次可用畫廊時間（資料庫已熱） | **4.48 毫秒** | **23.65 毫秒** | **143.55 毫秒** |
| 快速拖曳捲軸期間主執行緒長任務（> 50 毫秒） | **0** | **0** | **0** |
| 縮圖清單匯入 | — | — | **3.26 秒**（每秒 15,300 個檔案） |

- **O(1) 鍵集游標分頁。** 五十萬筆以上資產每頁不到 1 毫秒，比 `OFFSET` 快 84 倍。
- **影格合併捲動。** 每個 `requestAnimationFrame` 最多一次響應式更新。
- **逐欄二分搜尋。** 瀑布流可見性由二分搜尋計算，而不是全庫掃描。
- **按需產生縮圖。** 可見影像優先解碼；預讀只在捲動停止後開始。
- **目錄指紋校驗。** 父目錄 `mtime` 檢查在重新掃描時帶來本機 2.5 倍、網路 5.6 倍的加速。

[效能架構與基準 →](docs/PERFORMANCE.md)

---

## 架構分層

<a href="docs/screenshots/architecture_dark.svg#gh-dark-mode-only"><img alt="Omera 架構：Vue 3 前端經 Tauri IPC 連接只做轉接的 omera 應用外殼、六個 Rust crate，以及 SQLite、資源協定、檔案監看、Civitai、發布與雲端備份等外部服務。" src="docs/screenshots/architecture_dark.svg" width="100%"></a>
<a href="docs/screenshots/architecture_light.svg#gh-light-mode-only"><img alt="Omera 架構：Vue 3 前端經 Tauri IPC 連接只做轉接的 omera 應用外殼、六個 Rust crate，以及 SQLite、資源協定、檔案監看、Civitai、發布與雲端備份等外部服務。" src="docs/screenshots/architecture_light.svg" width="100%"></a>

Tauri 2 · Rust（2021）· Vue 3.5 · TypeScript 5.6 · Vite 6 · SQLite（WAL）· Rayon · ONNX Runtime。

外殼只做轉接：驗證輸入、按需加鎖、呼叫 crate、回傳 Serde 值。業務邏輯在六個 crate 裡；網路、解碼與推論工作期間不會持有共享鎖。

---

## 常用快速鍵

| 快速鍵 | 動作 | 快速鍵 | 動作 |
|:---|:---|:---|:---|
| `Space` / `Enter` | 開啟或關閉燈箱 | `0` – `5` | 設定星級（0 為清除） |
| `F` | 切換收藏 | `B` | 顯示/隱藏側邊欄 |
| `I` | 顯示/隱藏檢查器 | `/` 或 `Ctrl+F` | 聚焦搜尋框 |
| `Ctrl+A` | 選取已載入項目 | `Esc` | 清除選取或關閉彈窗 |
| `Ctrl+O` | 資料夾精靈 | `Ctrl+,` | 設定 |
| `Ctrl+G` | 合併堆疊 | `Ctrl+Shift+G` | 解散堆疊 |
| `Alt+S` | 設定堆疊封面 | `C` | 並排對比 |
| `Delete` | 移至回收筒 | `?` | 快速鍵說明 |

所有操作都能只用鍵盤完成，沒有只能拖曳的步驟。

---

<a id="downloads"></a>

## 下載安裝

前往 **[GitHub Releases](https://github.com/BerryUIKI/Omera/releases/latest)** 取得。每個安裝包旁都有對應的 `.minisig` 簽章。

| 平台 | 架構 | 格式 | 檔名 |
|:---|:---|:---|:---|
| **Windows** | x86_64 | MSI | `Omera_<version>_x64_en-US.msi` |
| **Windows** | x86_64 | NSIS 安裝包 | `Omera_<version>_x64-setup.exe` |
| **macOS** | Apple Silicon (arm64) | DMG | `Omera_<version>_aarch64.dmg` |
| **macOS** | Apple Silicon (arm64) | 應用程式包 | `Omera_aarch64.app.tar.gz` |
| **Linux** | x86_64 | AppImage | `Omera_<version>_amd64.AppImage` |
| **Linux** | x86_64 | Debian | `Omera_<version>_amd64.deb` |
| **Linux** | x86_64 | RPM | `Omera-<version>-1.x86_64.rpm` |
| **瀏覽器** | Chrome / Edge | 擴充功能 | `omera-capture-<version>.zip` |
| **Windows** | x86_64 | CLI | `omera-cli-<version>-windows-x64.zip` |
| **macOS** | Apple Silicon (arm64) | CLI | `omera-cli-<version>-macos-aarch64.zip` |
| **Linux** | x86_64 | CLI | `omera-cli-<version>-linux-x64.zip` |

目前矩陣涵蓋 Windows x64、macOS Apple Silicon 與 Linux x64。不提供 Intel macOS 版本與可攜 ZIP。擷取擴充功能與安裝包分開打包，並保留自己的 manifest 版本號。`omera-cli` 壓縮檔包含 CLI 二進位與 `LICENSE`，使用與安裝包相同的 `.minisig` 金鑰簽章，桌面安裝程式不隨附它；各平台的 MCP 設定路徑見 [docs/CLI.md](docs/CLI.md#release-archives)。

---

## 原始碼建置指南

**環境準備：** Node.js 18+ 與 pnpm、透過 [rustup](https://rustup.rs/) 安裝的 Rust 1.75+，以及平台工具鏈 —— Windows 上的 MSVC Build Tools、macOS 上的 Xcode 命令列工具、Linux 上的 `libwebkit2gtk-4.1-dev`。

```bash
git clone https://github.com/BerryUIKI/Omera.git
cd Omera

pnpm install          # 安裝前端相依套件
pnpm dev:desktop      # 開發模式，支援熱重載
pnpm tauri build      # 打包正式版 → src-tauri/target/release/bundle/
```

編譯 `src-tauri` 之前 `dist/` 必須存在：`tauri::generate_context!` 會在編譯期嵌入 `frontendDist`。

<details>
<summary>官網與截圖工具</summary>

```bash
pnpm dev                                  # Vite 執行於 http://localhost:1420
node scripts/capture-site-shots.mjs       # 產生本 README 使用的截圖
node scripts/generate-readme-diagrams.mjs # 產生上面兩張示意圖
```

官網位於 [BerryUIKI/Omera-Website](https://github.com/BerryUIKI/Omera-Website)，網址為 <https://omera.cuevell.com/>。它是與應用程式共用 token 層的純 HTML 與 CSS：其中的 `assets/tokens.css` 是 `src/design-tokens/tokens.css` 的逐位元組副本，`assets/site.css` 裡的每條規則都只透過 `--om-*` 變數取值。字型為自架 WOFF2 —— 沒有任何 CDN 請求，否則會與離線承諾自相矛盾。

</details>

---

## 開發路線圖

<a href="docs/screenshots/roadmap_status_dark.svg#gh-dark-mode-only"><img alt="1.1.1 之後的 Omera 路線圖：二十個里程碑已完成，兩個進行中。里程碑 25 在 main 上加入桌面端多庫切換；reference to generation 順延到 1.0 之後。" src="docs/screenshots/roadmap_status_dark.svg" width="100%"></a>
<a href="docs/screenshots/roadmap_status_light.svg#gh-light-mode-only"><img alt="1.1.1 之後的 Omera 路線圖：二十個里程碑已完成，兩個進行中。里程碑 25 在 main 上加入桌面端多庫切換；reference to generation 順延到 1.0 之後。" src="docs/screenshots/roadmap_status_light.svg" width="100%"></a>

**已發布。** 1.1.1，2026-12-26（macOS 原生視窗邊框）。1.1.0 於 2026-12-25 發佈（CLI 與 MCP 存取，里程碑 24），1.0.0 於 2026-12-13 發佈。

**已在 `main`，尚未發佈。** 里程碑 25，桌面端多庫切換：列出、建立、註冊、切換與移除圖庫，並依圖庫隔離縮圖、備份與雲端狀態。

**仍在進行。** 里程碑 15（影片）程式碼已完成，等待真實素材驗證；里程碑 17（ComfyUI 工作室）還有管線深度待補。

**接下來。** 里程碑 26 是單寫者團隊工作流（遠端根目錄、唯讀連結資料夾、`omera-cli` 發佈資產、可攜清單中的整理欄位）；里程碑 27 是遠期的團隊工作室帳號與權限。里程碑 18 與 19（區域網路 Web 夥伴、色彩分析）與 *reference to generation* 在其後。詳見 [TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md](docs/TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md)。

[完整清單 →](docs/ROADMAP.md)

---

## 參與貢獻

歡迎提交缺陷回報、功能請求、新的中繼資料解析器與翻譯。

1. 從最新的 `main` 拉出分支，並向 `main` 提交 PR。
2. 閱讀 [CONTRIBUTING.md](CONTRIBUTING.md) 與 [AGENTS.md](AGENTS.md)。
3. 交付前對齊 CI：

```bash
pnpm run build
pnpm run test:stack
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## 開源授權

**[Apache-2.0](LICENSE)**，版權 © 2026 BerryUIKI。

Omera 與它所讀取的任何生成工具都沒有隸屬關係。「Works with ComfyUI」描述的是一個檔案格式讀取器，而非合作關係。

---

## 特別致謝

Omera 建立在這些專案之上：

- [Tauri](https://tauri.app) — 輕量跨平台應用外殼
- [Vue.js](https://vuejs.org) — 漸進式 JavaScript 框架
- [Rust](https://www.rust-lang.org) 與 [Rayon](https://github.com/rayon-rs/rayon) — 安全併發
- [rusqlite](https://github.com/rusqlite/rusqlite) — SQLite 綁定
- [ONNX Runtime](https://onnxruntime.ai) — 跨平台推論
- [CLIP](https://github.com/openai/CLIP) 與 [SigLIP](https://arxiv.org/abs/2303.15343) — 視覺語言模型
- [WD14 Tagger](https://huggingface.co/SmilingWolf) — 動漫影像分類
- [Inter](https://rsms.me/inter/) 與 [JetBrains Mono](https://www.jetbrains.com/lp/mono/) — 介面字型，SIL OFL 1.1

---

<div align="center">

**[回到頂端](#omera)**

<a href="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date&theme=dark#gh-dark-mode-only"><img alt="Star 歷史" src="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date&theme=dark" width="600"></a>
<a href="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date#gh-light-mode-only"><img alt="Star 歷史" src="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date" width="600"></a>

<sub>本機優先 · 無損中繼資料 · Apache-2.0。</sub>

</div>
