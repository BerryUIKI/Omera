import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, "..");

const read = (...segments) => fs.readFileSync(path.join(rootDir, ...segments), "utf-8");

test("tokens.css owns every colour and stays literal-free outside its own definitions", () => {
  const tokens = read("src", "design-tokens", "tokens.css");
  // The generated palette is the one file allowed literal colour.
  assert.match(tokens, /--om-bg-canvas:\s*#0F0F13;/);
  assert.match(tokens, /--om-signal-action:\s*#12B5CB;/);
  assert.match(tokens, /--om-signal-value:\s*#D9990F;/);
  assert.match(tokens, /\[data-om-theme="light"\]/);

  // style.css aliases the palette and carries no hex of its own.
  const css = read("src", "style.css");
  assert.doesNotMatch(css, /#[0-9a-fA-F]{3,8}\b/);
  assert.match(css, /@import "\.\/design-tokens\/tokens\.css";/);
  assert.match(css, /--color-bg-app:\s*var\(--om-graphite-950\);/);
  assert.match(css, /--color-accent:\s*var\(--om-signal-action\);/);
});

test("fonts are self-hosted woff2 with display swap and no remote origin", () => {
  const css = read("src", "style.css");
  assert.match(css, /font-family:\s*"Inter";/);
  assert.match(css, /font-family:\s*"JetBrains Mono";/);
  assert.match(css, /url\("\.\/assets\/fonts\/inter-var\.woff2"\)/);
  assert.match(css, /url\("\.\/assets\/fonts\/jetbrains-mono-var\.woff2"\)/);
  assert.match(css, /font-display:\s*swap;/);
  assert.doesNotMatch(css, /fonts\.googleapis\.com|fonts\.gstatic\.com|https?:\/\/[^)]*\.woff2/);
  for (const font of ["inter-var.woff2", "jetbrains-mono-var.woff2"]) {
    assert.ok(fs.existsSync(path.join(rootDir, "src", "assets", "fonts", font)), `${font} is vendored`);
  }
});

test("light theme resolves to the paper depth and leaves no illegible select options", () => {
  const css = read("src", "style.css");
  assert.match(css, /:root\[data-theme="light"\]\s*\{[^}]*color-scheme:\s*light;/);
  assert.match(css, /select\s*option\s*\{[^}]*color:\s*var\(--om-text-primary\);/);
  assert.match(css, /select\s*option\s*\{[^}]*background-color:\s*var\(--om-bg-raised\);/);
  assert.match(css, /:focus-visible\s*\{[^}]*outline:\s*2px\s*solid\s*var\(--om-line-focus\);[^}]*outline-offset:\s*2px;/);
});

test("SettingsModal.vue uses theme variables for select-input and url-input", () => {
  const vue = read("src", "components", "SettingsModal.vue");
  const selectMatch = vue.match(/\.select-input\s*\{([^}]+)\}/);
  assert.ok(selectMatch, ".select-input rule should exist");
  assert.match(selectMatch[1], /color:\s*var\(--color-text-primary\)/);
  const urlMatch = vue.match(/\.url-input\s*\{([^}]+)\}/);
  assert.ok(urlMatch, ".url-input rule should exist");
  assert.match(urlMatch[1], /color:\s*var\(--color-text-primary\)/);
});

test("SortBar.vue uses theme variables instead of hardcoded dark colors", () => {
  const vue = read("src", "components", "SortBar.vue");
  const sortSelectMatch = vue.match(/\.sort-select\s*\{([^}]+)\}/);
  assert.ok(sortSelectMatch, ".sort-select rule should exist");
  assert.match(sortSelectMatch[1], /border:\s*1px solid var\(--om-line-rule\)/);
  assert.match(sortSelectMatch[1], /color:\s*var\(--om-text-secondary\)/);
});

test("TitleBar.vue draws the brand mark, not a bitmap logo", () => {
  const vue = read("src", "components", "TitleBar.vue");
  assert.match(vue, /\.brand-title\s*\{[^}]*width: 52px;[^}]*height: 14px;/);
  assert.match(vue, /omera-wordmark-on-dark\.svg/);
  assert.doesNotMatch(vue, /<BrandMark/);
  assert.doesNotMatch(vue, /assets\/logo\.png/);
});

test("Core components and modals use semantic theme variables instead of hardcoded dark colors", () => {
  // Surfaces read the token layer directly: menus and dialogs are raised, the
  // status bar is the panel depth. No literal colour, no legacy alias.
  const menuBar = read("src", "components", "MenuBar.vue");
  assert.match(menuBar, /background:\s*var\(--om-bg-raised\)/);

  const statusBar = read("src", "components", "StatusBar.vue");
  assert.match(statusBar, /background:\s*var\(--om-bg-panel\)/);

  const virtualGrid = read("src", "components", "VirtualGrid.vue");
  assert.match(virtualGrid, /background:\s*var\(--om-bg-raised\)/);
  assert.match(virtualGrid, /box-shadow:\s*0 0 0 2px var\(--om-bg-canvas\), 0 0 0 3\.5px var\(--om-signal-action\)/);

  const updateModal = read("src", "components", "UpdateModal.vue");
  assert.match(updateModal, /background:\s*var\(--om-bg-raised\)/);

  const promptStats = read("src", "components", "PromptStatsModal.vue");
  assert.match(promptStats, /background:\s*var\(--om-bg-raised\)/);

  const diagModal = read("src", "components", "ThumbnailDiagnosticsModal.vue");
  assert.match(diagModal, /background:\s*var\(--om-bg-raised\)/);

  const autoTagModal = read("src", "components", "AutoTagModal.vue");
  assert.match(autoTagModal, /\.section-title\s*\{[^}]*color:\s*var\(--color-text-primary\)/);
});

test("InspectorPane.vue uses semantic theme tokens for title, tags, and container borders", () => {
  const vue = read("src", "components", "InspectorPane.vue");
  // The section label uses the muted overline register; the filename is body.
  assert.match(vue, /\.inspector-title\s*\{[^}]*color:\s*var\(--om-text-muted\)/);
  assert.match(vue, /\.file-name\s*\{[^}]*color:\s*var\(--om-text-primary\)/);
  // Field values are machine facts: mono, tabular.
  assert.match(vue, /\.param-val\s*\{[^}]*font-family:\s*var\(--om-font-mono\)/);
  assert.match(vue, /\.param-val\s*\{[^}]*font-variant-numeric:\s*tabular-nums/);
});

test("the app icon ladder comes from the brand generator and the mark is drawn from SVG", () => {
  for (const icon of ["icon.icns", "icon.ico", "icon.png", "32x32.png", "128x128.png", "128x128@2x.png"]) {
    assert.ok(fs.existsSync(path.join(rootDir, "src-tauri", "icons", icon)), `${icon} ships`);
  }
  const titlebar = read("src", "components", "BrandMark.vue");
  assert.match(titlebar, /omera-mark-compact\.svg/);
  assert.match(titlebar, /data-om-theme="dark"/);
});
