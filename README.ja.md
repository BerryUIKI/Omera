<div align="center">

<a href="docs/brand/assets/logos/omera-primary-on-dark.svg#gh-dark-mode-only"><img alt="Omera" src="docs/brand/assets/logos/omera-primary-on-dark.svg" width="320"></a>
<a href="docs/brand/assets/logos/omera-primary.svg#gh-light-mode-only"><img alt="Omera" src="docs/brand/assets/logos/omera-primary.svg" width="320"></a>

**AI 生成画像のためのローカル資産管理とプロンプトスタジオ。**

Omera は自分のディスクにある 10 万点以上の生成画像を索引化し、ファイルごとのプロンプトとパラメータを読み取り、ワークフローを ComfyUI や WebUI へ返します。既定でオフライン、Apache-2.0。

**[English](README.md)** | **[简体中文](README.zh-CN.md)** | **[繁體中文](README.zh-TW.md)** | **[日本語](README.ja.md)** | **[公式サイト](https://omera.cuevell.com/)**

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

<a href="docs/screenshots/studio_dark.svg#gh-dark-mode-only"><img alt="Omera のウィンドウ：ライブラリのサイドバー、シアンの選択リングが付いた 1 枚を含む仮想ギャラリー、その画像のプロンプト・モデル・サンプラー・ステップ数・CFG・シードを示すインスペクター。" src="docs/screenshots/studio_dark.svg" width="100%"></a>
<a href="docs/screenshots/studio_light.svg#gh-light-mode-only"><img alt="Omera のウィンドウ：ライブラリのサイドバー、シアンの選択リングが付いた 1 枚を含む仮想ギャラリー、その画像のプロンプト・モデル・サンプラー・ステップ数・CFG・シードを示すインスペクター。" src="docs/screenshots/studio_light.svg" width="100%"></a>

<sub>実行中のアプリケーションの実際のスクリーンショット。`node scripts/capture-site-shots.mjs` で生成。1 枚を選択し、1 つのプロンプトを開いた状態。</sub>

---

## クイックスタート

1. **ダウンロード** — [最新リリース](https://github.com/BerryUIKI/Omera/releases/latest)から自分のプラットフォームの署名済みインストーラを取得して実行します。
2. **ライブラリを選ぶ** — WebUI、ComfyUI、NovelAI の出力フォルダを *外部リンク*（その場で参照、コピーなし）または *AIGC パイプライン*（バックグラウンドで新しい出力を取り込む）として指定します。
3. **閲覧する** — 最初のスキャンから数秒でギャラリーは索引化され検索可能になります。評価、タグ、スタック、比較、書き出しはメタデータを保ったまま行えます。

旧 Berry ライブラリが見つかった場合、Omera はプレビューを表示し、何かを取り込む前にあなたの確認を待ちます。旧データの削除は、別途明確な確認を必要とする独立した手順です。

---

## 1.1.0 とは

Omera 1.1 は CLI と MCP のリリースです。CLI/MCP RFC の全体が独立した `omera-cli` バイナリと stdio MCP サーバーとして出荷され、デスクトップアプリと同じライブラリを直接開けます。あわせてデスクトップの整合性と復旧、行方不明メディアのアルバム、SigLIP 2 意味検索が加わりました。

- **エージェント向け CLI と MCP。** `omera-cli` は `omera.db` を直接開いてスクリプトから利用でき（`--json`、安定した終了コード）、`omera-cli mcp` は Model Context Protocol で最小権限のアクセスを提供します。[docs/CLI.md](docs/CLI.md) を参照してください。
- **デスクトップの整合性と復旧。** アプリは再起動なしで CLI/MCP の外部書き込みを検知し、ファイル操作はジャーナルに記録されるため、中断された移動・コピー・ゴミ箱移動を復旧できます。
- **行方不明メディアのアルバム。** ディスクから消えたファイルは評価、タグ、アルバム、メモを保持したまま予約アルバムに待機し、ファイルが戻ると自動的に復元されます。
- **SigLIP 2 意味検索。** アプリ内で SigLIP 2 をダウンロードして検証し、意味検索の結果は現在のフォルダ、アルバム、タグ、受信箱に追従して実際の合計数でページングします。

1.0 のアイデンティティ（単一のトークン層、単一の描画アイコンセット、シアンとアンバー、Windows x64・macOS Apple Silicon・Linux x64 の署名済みインストーラ）は変わりません。データベースは初回起動時に v21 から v30 へ自動でアップグレードされます。[変更履歴 →](CHANGELOG.md)

---

## 主な機能

### 大規模ライブラリのためのギャラリー

- **SQLite 上の仮想グリッド。** 5 万点で 143.55 ミリ秒で操作可能になり、スクロールバーを速く動かしている間もメインスレッドの長いタスクはありません。
- **安定した密度。** ウィンドウを変えてもカード幅は一定で、グリッドが列を増減します。
- **グリッド、メイソンリー、テーブル。** 縦横比が混在するならウォーターフォール、一覧性なら正方形グリッド、メタデータ列ならテーブル。サムネイルは 130〜360 px で拡縮できます。
- **ライトボックス。** `Space` または `Enter` で全画面ビューア。ホイール拡大、パン、キーボード移動に対応します。
- **ファセット絞り込み。** 評価、カラータグ、アルバム、フォルダ、メディア種別、長さ、フレームレート、モーションスコアで絞り込めます。

### プロンプトとパラメータの復元

ポジティブ／ネガティブプロンプト、モデル、ハッシュ、サンプラー、ステップ数、CFG、シード、寸法、完全なワークフロー JSON をファイル自身から読み取ります。

| プラットフォーム | 取得元 |
|:---|:---|
| **AUTOMATIC1111 / SD.Next / Forge** | PNG `tEXt`/`iTXt` parameters、WebP EXIF |
| **ComfyUI** | prompt と workflow のグラフ JSON、LoRA Loader 検出 |
| **NovelAI** | Comment と Description の署名 |
| **Fooocus / Fooocus-MRE** | パラメータ解析とベースモデル解決 |
| **InvokeAI / EasyDiffusion** | 埋め込みメタデータと JSON サイドカー |
| **Flux.1 / SD3.5** | A1111/Forge の guidance フィールド、ComfyUI の二重テキストエンコーダ |
| **サイドカーファイル** | `.txt` の併置メタデータ |

コンテナ：PNG · JPG/JPEG · WebP · AVIF · MP4 · WebM。

### ComfyUI へワークフローを返す

- **ComfyUI へドラッグ。** カードを ComfyUI のキャンバスへドロップすると、その画像自身のメタデータからノードグラフが再構築されます。
- **WebUI へドラッグ。** PNG Info へドロップすれば、すべての生成パラメータが同じように戻ります。
- **インスペクターから送信。** 開いている画像のボタンひとつで、キーボードから離れずに同じことができます。

### スタック、タグ、スマートフォルダ

- **連続生成のスタック化。** プロンプトの近い連続生成は表紙を選べるポーカーカード風のスタックにまとまり、範囲選択と 1 クリックの平坦化に対応します。
- **比較。** 複数画像のパンとズームを同期し、パラメータの差分をピクセル単位で示します。
- **フォルダタグ。** タグはフォルダに付き、継承は任意です。ネストしたパス上のタグはちょうど 1 回だけ適用されます。
- **スマートフォルダ。** 保存されたクエリで、サイドバーに件数が表示されます。ルールが解析できなくなると、黙って空になる代わりにエラー状態を示します。
- **インボックス。** 取り込み・ドロップ・キャプチャの際に行き先がない項目は、拒否されずインボックスに入ります。

### 端末上で動く検索

- **CLIP と SigLIP。** ローカルの ONNX 埋め込みによる意味検索。間にサービスはありません。
- **WD14 自動タグ付け。** Danbooru 形式のタグを信頼度しきい値付きで端末内で生成します。
- **類似検索。** 任意の 1 枚から構図の近い作品を探せます。
- **LoRA カタログ。** ローカルの重みを走査し、学習タグとトリガーワードを読み、Civitai の学習済み語を取り込み、正しい重み構文で挿入します。
- **プロンプト分析。** 語の頻度と平均評価の相関を表示します。
- **モデル管理。** ハッシュによる Civitai 照会、プレビューカードのローカルキャッシュ、更新バッジ。

<a href="docs/screenshots/models_dark.svg#gh-dark-mode-only"><img alt="スタジオの上に開いたモデル管理ダイアログ：ハッシュ、キャッシュされた Civitai タイトル、更新バッジを伴うチェックポイント行。" src="docs/screenshots/models_dark.svg" width="100%"></a>
<a href="docs/screenshots/models_light.svg#gh-light-mode-only"><img alt="スタジオの上に開いたモデル管理ダイアログ：ハッシュ、キャッシュされた Civitai タイトル、更新バッジを伴うチェックポイント行。" src="docs/screenshots/models_light.svg" width="100%"></a>

<sub>チェックポイントのカタログ。ハッシュのバッジは読み取り専用の事実で、新しい版の公開だけが画面上で唯一のアンバーの印です。</sub>

### バックアップと書き出し

- **S3 / WebDAV スナップショットバックアップ。** ホットな `VACUUM INTO` スナップショットを AWS S3、Cloudflare R2、MinIO、Backblaze B2、WebDAV へ送り、スキーマ検証とロールバック保護を伴います。
- **増分メディアミラーリング（単方向メディアアップロード）。** ライブラリのメディアを S3、WebDAV、ネットワークパスへ単方向アップロードでミラーリングします。ファイルサイズと SHA-256 の変更検出、トークンバケットの帯域制御、ドライラン、キャンセル可能なマルチスレッドに対応します。リモートからローカルへの取得、ETag 差分照合、双方向同期は計画中で、このリリースは単方向アップロードのままです。
- **一括書き出し。** マルチスレッドの WebP/JPEG/PNG 変換と、4 段階のプライバシーメタデータ除去、ファイル名テンプレート。
- **HTML ショーケース。** 依存ゼロの単一 `index.html` に、レスポンシブなギャラリー、ライトボックス、プロンプトインスペクター、即時絞り込みを含めます。

### 多言語化とアップデート

- **7 言語。** English · 简体中文 · 繁體中文 · 日本語 · Deutsch · Français · Español。既定ではシステム言語に従います。
- **署名済みアップデータ。** `ヘルプ → アップデートを確認…` で取得したインストーラは、実行前に署名が検証されます。

---

## パフォーマンス

ギャラリーはファイルシステムの照合より前に、索引化されたデータベースから描画されます。

| 指標 | 1 千点 | 1 万点 | 5 万点 |
|:---|:---:|:---:|:---:|
| 使えるギャラリーまでの時間（DB が暖まった状態） | **4.48 ミリ秒** | **23.65 ミリ秒** | **143.55 ミリ秒** |
| スクロールバーの高速移動中のメインスレッド長タスク（> 50 ミリ秒） | **0** | **0** | **0** |
| サムネイルマニフェストの取り込み | — | — | **3.26 秒**（毎秒 15,300 ファイル） |

- **O(1) キーセットページネーション。** 50 万点以上で 1 ページ 1 ミリ秒未満、`OFFSET` より 84 倍高速。
- **フレーム単位で合流するスクロール。** `requestAnimationFrame` あたり最大 1 回のリアクティブ更新。
- **列ごとの二分探索。** ウォーターフォールの可視性は全件走査ではなく二分探索で算出します。
- **必要な分だけサムネイル生成。** 可視画像を先にデコードし、先読みはスクロールが落ち着いてから始まります。
- **ディレクトリ指紋による間引き。** 親 `mtime` の確認で、再スキャンがローカル 2.5 倍、ネットワーク 5.6 倍速くなります。

[パフォーマンスの設計とベンチマーク →](docs/PERFORMANCE.md)

---

## アーキテクチャ

<a href="docs/screenshots/architecture_dark.svg#gh-dark-mode-only"><img alt="Omera の構成：Tauri IPC を介した Vue 3 フロントエンド、アダプタのみの omera シェル、6 つの Rust クレート、および SQLite・アセットプロトコル・ファイル監視・Civitai・リリース・クラウドなどの外部サービス。" src="docs/screenshots/architecture_dark.svg" width="100%"></a>
<a href="docs/screenshots/architecture_light.svg#gh-light-mode-only"><img alt="Omera の構成：Tauri IPC を介した Vue 3 フロントエンド、アダプタのみの omera シェル、6 つの Rust クレート、および SQLite・アセットプロトコル・ファイル監視・Civitai・リリース・クラウドなどの外部サービス。" src="docs/screenshots/architecture_light.svg" width="100%"></a>

Tauri 2 · Rust（2021）· Vue 3.5 · TypeScript 5.6 · Vite 6 · SQLite（WAL）· Rayon · ONNX Runtime。

シェルはアダプタのみです。入力を検証し、必要な状態だけをロックし、クレートを呼び、Serde の値を返します。業務ロジックは 6 つのクレートにあり、ネットワーク・デコード・推論の作業中に共有ロックを保持しません。

---

## 主なショートカットキー

| ショートカット | 動作 | ショートカット | 動作 |
|:---|:---|:---|:---|
| `Space` / `Enter` | ライトボックスの開閉 | `0` – `5` | 星評価（0 で解除） |
| `F` | お気に入りの切替 | `B` | サイドバーの表示切替 |
| `I` | インスペクターの表示切替 | `/` または `Ctrl+F` | 検索欄へフォーカス |
| `Ctrl+A` | 読み込み済み項目を選択 | `Esc` | 選択解除またはモーダルを閉じる |
| `Ctrl+O` | フォルダウィザード | `Ctrl+,` | 設定 |
| `Ctrl+G` | スタックを統合 | `Ctrl+Shift+G` | スタックを解除 |
| `Alt+S` | スタックの表紙を設定 | `C` | 並べて比較 |
| `Delete` | ゴミ箱へ移動 | `?` | ショートカット一覧 |

すべての操作はキーボードだけで完結し、ドラッグ専用の手順はありません。

---

<a id="downloads"></a>

## ダウンロード

**[GitHub Releases](https://github.com/BerryUIKI/Omera/releases/latest)** から取得してください。各インストーラには `.minisig` 署名が併置されます。

| プラットフォーム | アーキテクチャ | 形式 | ファイル名 |
|:---|:---|:---|:---|
| **Windows** | x86_64 | MSI | `Omera_<version>_x64_en-US.msi` |
| **Windows** | x86_64 | NSIS インストーラ | `Omera_<version>_x64-setup.exe` |
| **macOS** | Apple Silicon (arm64) | DMG | `Omera_<version>_aarch64.dmg` |
| **macOS** | Apple Silicon (arm64) | アプリバンドル | `Omera_aarch64.app.tar.gz` |
| **Linux** | x86_64 | AppImage | `Omera_<version>_amd64.AppImage` |
| **Linux** | x86_64 | Debian | `Omera_<version>_amd64.deb` |
| **Linux** | x86_64 | RPM | `Omera-<version>-1.x86_64.rpm` |
| **ブラウザ** | Chrome / Edge | 拡張機能 | `omera-capture-<version>.zip` |
| **Windows** | x86_64 | CLI | `omera-cli-<version>-windows-x64.zip` |
| **macOS** | Apple Silicon (arm64) | CLI | `omera-cli-<version>-macos-aarch64.zip` |
| **Linux** | x86_64 | CLI | `omera-cli-<version>-linux-x64.zip` |

現在のマトリクスは Windows x64、macOS Apple Silicon、Linux x64 です。Intel Mac 版とポータブル ZIP は配布していません。キャプチャ拡張はインストーラとは別にパッケージされ、独自の manifest バージョンを持ちます。`omera-cli` のアーカイブは CLI バイナリと `LICENSE` を含み、インストーラと同じ `.minisig` キーで署名されます。デスクトップインストーラには同梱されません。プラットフォームごとの MCP 設定パスは [docs/CLI.md](docs/CLI.md#release-archives) を参照してください。

---

## ソースからのビルド

**前提：** Node.js 18+ と pnpm、[rustup](https://rustup.rs/) による Rust 1.75+、そしてプラットフォームのツールチェーン —— Windows は MSVC Build Tools、macOS は Xcode のコマンドラインツール、Linux は `libwebkit2gtk-4.1-dev`。

```bash
git clone https://github.com/BerryUIKI/Omera.git
cd Omera

pnpm install          # フロントエンドの依存関係
pnpm dev:desktop      # 開発モード（ホットリロード）
pnpm tauri build      # リリースビルド → src-tauri/target/release/bundle/
```

`src-tauri` をコンパイルするコマンドの前に `dist/` が必要です。`tauri::generate_context!` が `frontendDist` をコンパイル時に埋め込むためです。

<details>
<summary>サイトとスクリーンショットのツール</summary>

```bash
pnpm dev                                  # Vite は http://localhost:1420
node scripts/capture-site-shots.mjs       # この README 用のスクリーンショット
node scripts/generate-readme-diagrams.mjs # 上の 2 つの図
```

サイトは [BerryUIKI/Omera-Website](https://github.com/BerryUIKI/Omera-Website) にあり、<https://omera.cuevell.com/> で配信されています。アプリケーションと同じトークン層の素の HTML と CSS です。`assets/tokens.css` は `src/design-tokens/tokens.css` の逐字节（バイト単位）のコピーで、`assets/site.css` のすべての規則は `--om-*` 変数だけで値を取ります。フォントは自前で配信する WOFF2 です —— CDN へのリクエストはオフラインの約束と矛盾するため、一切ありません。

</details>

---

## ロードマップ

<a href="docs/screenshots/roadmap_status_dark.svg#gh-dark-mode-only"><img alt="1.1.1 以降の Omera ロードマップ：20 個のマイルストーンが完了し 2 個が進行中。マイルストーン 25 が main にデスクトップの複数ライブラリ切り替えを追加し、reference to generation は 1.0 後に延期された。" src="docs/screenshots/roadmap_status_dark.svg" width="100%"></a>
<a href="docs/screenshots/roadmap_status_light.svg#gh-light-mode-only"><img alt="1.1.1 以降の Omera ロードマップ：20 個のマイルストーンが完了し 2 個が進行中。マイルストーン 25 が main にデスクトップの複数ライブラリ切り替えを追加し、reference to generation は 1.0 後に延期された。" src="docs/screenshots/roadmap_status_light.svg" width="100%"></a>

**出荷済み。** 2026-12-26 に 1.1.1（macOS のネイティブウィンドウ枠）。2026-12-25 に 1.1.0（CLI と MCP アクセス、マイルストーン 24）、2026-12-13 に 1.0.0 が出荷されました。

**`main` 上で未リリース。** マイルストーン 25、デスクトップの複数ライブラリ切り替え：ライブラリの一覧・作成・登録・切り替え・削除と、ライブラリごとのサムネイル・バックアップ・クラウド状態。

**進行中。** マイルストーン 15（動画）はコードが完成し、実メディアでの検証を待っています。マイルストーン 17（ComfyUI スタジオ）にはパイプラインの深さが残っています。

**次。** マイルストーン 26 は単一書き手のチームワークフロー（リモートルート、読み取り専用リンクフォルダ、`omera-cli` のリリースアセット、ポータブルマニフェストのキュレーション項目）、マイルストーン 27 は長期的なチームスタジオのアカウントと権限です。マイルストーン 18 と 19（LAN Web コンパニオン、カラー分析）と *reference to generation* はその後に続きます。詳細は [TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md](docs/TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md)。

[完全なチェックリスト →](docs/ROADMAP.md)

---

## コントリビュート

バグ報告、機能要望、新しいメタデータパーサー、翻訳を歓迎します。

1. 最新の `main` からブランチを切り、`main` へプルリクエストを送ります。
2. [CONTRIBUTING.md](CONTRIBUTING.md) と [AGENTS.md](AGENTS.md) を読んでください。
3. 引き渡す前に CI と揃えます：

```bash
pnpm run build
pnpm run test:stack
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## ライセンス

**[Apache-2.0](LICENSE)**、著作権 © 2026 BerryUIKI。

Omera は、読み取る生成ツールのいずれとも提携していません。「Works with ComfyUI」はファイル形式のリーダーであることを述べており、パートナーシップではありません。

---

## 謝辞

Omera はこれらのプロジェクトの上に成り立っています：

- [Tauri](https://tauri.app) — 軽量なクロスプラットフォームのアプリシェル
- [Vue.js](https://vuejs.org) — 漸進的な JavaScript フレームワーク
- [Rust](https://www.rust-lang.org) と [Rayon](https://github.com/rayon-rs/rayon) — 安全な並行性
- [rusqlite](https://github.com/rusqlite/rusqlite) — SQLite バインディング
- [ONNX Runtime](https://onnxruntime.ai) — クロスプラットフォーム推論
- [CLIP](https://github.com/openai/CLIP) と [SigLIP](https://arxiv.org/abs/2303.15343) — 視覚言語モデル
- [WD14 Tagger](https://huggingface.co/SmilingWolf) — アニメ画像の分類
- [Inter](https://rsms.me/inter/) と [JetBrains Mono](https://www.jetbrains.com/lp/mono/) — インターフェースの書体、SIL OFL 1.1

---

<div align="center">

**[トップへ戻る](#omera)**

<a href="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date&theme=dark#gh-dark-mode-only"><img alt="Star 履歴" src="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date&theme=dark" width="600"></a>
<a href="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date#gh-light-mode-only"><img alt="Star 履歴" src="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date" width="600"></a>

<sub>ローカル優先 · 可逆メタデータ · Apache-2.0。</sub>

</div>
