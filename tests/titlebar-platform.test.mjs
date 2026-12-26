import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { randomUUID } from "node:crypto";
import { pathToFileURL } from "node:url";
import ts from "typescript";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import { createSSRApp, h } from "vue";
import { renderToString } from "vue/server-renderer";
import { isMacOS } from "../src/utils/platform.ts";

const rootDir = path.resolve(import.meta.dirname, "..");
const read = (...segments) => fs.readFileSync(path.join(rootDir, ...segments), "utf-8");

async function renderTitleBar({ userAgent, platform }) {
  const filename = path.resolve(rootDir, "src/components/TitleBar.vue");
  const { descriptor } = parse(fs.readFileSync(filename, "utf-8"), { filename: "TitleBar.vue" });
  const script = compileScript(descriptor, { id: "titlebar-platform", inlineTemplate: false });
  const template = compileTemplate({
    id: "titlebar-platform",
    filename: "TitleBar.vue",
    source: descriptor.template.content,
    ssr: true,
    compilerOptions: { bindingMetadata: script.bindings },
  });
  assert.deepEqual(template.errors, []);

  const key = `titlebar_test_${randomUUID()}`;
  globalThis[key] = { userAgent, platform };
  let code = script.content
    .replace("export default", "const component =")
    .replace(/import \{ getCurrentWindow \} from [^;]+;/, 'const getCurrentWindow = () => ({ isMaximized: async () => false, onResized: async () => () => {} });')
    .replace(
      /import \{ t \} from [^;]+;/,
      'const t = new Proxy({}, { get: () => ({}) });',
    )
    .replace(
      /import \{ isMacOS \} from [^;]+;/,
      `const isMacOS = () => { const env = globalThis[${JSON.stringify(key)}]; const ua = env.userAgent ?? (typeof navigator !== "undefined" ? navigator.userAgent : ""); const plat = env.platform ?? (typeof navigator !== "undefined" ? navigator.platform : ""); return /Mac/i.test(ua) || /Mac/i.test(plat); };`,
    )
    .replace(/import BrandMark from [^;]+;/, 'const BrandMark = { ssrRender(_ctx, push) { push(`<img class="brand-mark" alt="Omera">`); }, render: () => null };');
  code += `\n${template.code.replace("export function ssrRender", "function ssrRender")}\ncomponent.ssrRender = ssrRender;\nexport default component;`;
  const temporary = path.resolve(rootDir, "tests", `.tmp-titlebar-${randomUUID()}.mjs`);
  fs.writeFileSync(
    temporary,
    ts.transpileModule(code, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ESNext } }).outputText,
  );
  try {
    const component = (await import(pathToFileURL(temporary).href)).default;
    const app = createSSRApp({ render: () => h(component, { title: "Omera" }) });
    return await renderToString(app);
  } finally {
    fs.rmSync(temporary, { force: true });
    delete globalThis[key];
  }
}

test("macOS uses the native overlay title bar instead of the frameless Windows chrome", () => {
  const base = JSON.parse(read("src-tauri", "tauri.conf.json"));
  const mac = JSON.parse(read("src-tauri", "tauri.macos.conf.json"));
  const windowConfig = { ...base.app.windows[0], ...mac.app.windows[0] };

  assert.equal(base.app.windows[0].decorations, false, "Windows/Linux keep the frameless title bar");
  assert.equal(windowConfig.decorations, true, "macOS keeps native window decorations for rounded corners");
  assert.equal(windowConfig.titleBarStyle, "Overlay", "content extends under the transparent title bar");
  assert.equal(windowConfig.hiddenTitle, true, "the custom TitleBar draws the brand, not a duplicate title");
  assert.ok(windowConfig.trafficLightPosition, "traffic lights are positioned for the 48 px title bar");
  assert.ok(windowConfig.trafficLightPosition.y <= 48);
});

test("macOS platform detection recognises the desktop webview user agent", () => {
  assert.equal(isMacOS("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", "MacIntel"), true);
  assert.equal(isMacOS("Mozilla/5.0 (Windows NT 10.0; Win64; x64)", "Win32"), false);
  assert.equal(isMacOS("Mozilla/5.0 (X11; Linux x86_64)", "Linux x86_64"), false);
});

test("TitleBar hides the custom Windows controls on macOS and reserves room for the traffic lights", async () => {
  const macHtml = await renderTitleBar({ userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", platform: "MacIntel" });
  assert.doesNotMatch(macHtml, /control-btn/);
  assert.match(macHtml, /titlebar is-macos/);
  assert.match(macHtml, /titlebar-controls/);

  const windowsHtml = await renderTitleBar({ userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)", platform: "Win32" });
  assert.match(windowsHtml, /control-btn minimize/);
  assert.match(windowsHtml, /control-btn maximize/);
  assert.match(windowsHtml, /control-btn close/);

  const css = read("src", "components", "TitleBar.vue");
  assert.match(css, /\.titlebar\.is-macos \.titlebar-left\s*\{[^}]*padding-left:\s*76px/);
});
