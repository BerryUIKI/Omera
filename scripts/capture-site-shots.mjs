#!/usr/bin/env node
/**
 * Capture the site's screenshots from the real interface.
 *
 * The identity hands no imagery to the brand (docs/brand/VISUAL_IDENTITY.md §8):
 * the pictures on the website and in the README are screenshots of the running
 * application, framed by a hairline, never tilted, never on a gradient. This
 * script produces them from `dev-preview.html`, which mounts the actual Vue
 * application against `dev/browser-bridge.ts` in a plain browser.
 *
 * It drives Chrome over the DevTools protocol using nothing but Node's built-in
 * WebSocket, so no browser-automation dependency is added to the repository.
 *
 *   pnpm dev &                        # Vite on http://localhost:1420
 *   node scripts/capture-site-shots.mjs
 *   SHOTS=models_light node scripts/capture-site-shots.mjs   # one capture only
 *
 * Writes PNGs into docs/screenshots/. Set CHROME_PATH to override the browser.
 * The website repository (BerryUIKI/Omera-Website) serves its own copies of the
 * SVG specimens, not these captures.
 */
import { spawn } from "node:child_process";
import { mkdir, writeFile, rm } from "node:fs/promises";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";

const ORIGIN = process.env.OMERA_PREVIEW_ORIGIN ?? "http://localhost:1420";
const PAGE = `${ORIGIN}/dev-preview.html`;
/* Screenshots live where the README expects them. */
const OUT_DIR = resolve("docs/screenshots");
const PROFILE = resolve("node_modules/.cache/omera-shot-profile");
const PORT = Number(process.env.CDP_PORT ?? 9333);
/* docs/brand/IMAGERY.md §2: the desktop viewport is 1440 × 900. */
const SHOT_WIDTH = 1440;
const SHOT_HEIGHT = 900;

const CHROME_CANDIDATES = [
  process.env.CHROME_PATH,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
  "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
];

function chromeBinary() {
  const found = CHROME_CANDIDATES.find((candidate) => candidate && existsSync(candidate));
  if (!found) {
    throw new Error("Chrome not found. Set CHROME_PATH to a Chrome or Chromium binary.");
  }
  return found;
}

const shots = [
  {
    // The workspace: gallery well, inspector holding one opened prompt, and the
    // cyan selection ring — the identity's one action moment per screen.
    name: "studio_dark",
    theme: "midnight",
    view: "grid",
    selectCard: true,
  },
  {
    // Paired with studio_dark: same view, same selection, only the theme changes.
    // A masonry copy here would shift every card against its dark counterpart.
    name: "studio_light",
    theme: "light",
    view: "grid",
    selectCard: true,
  },
  {
    // Selection cleared: no action colour on the screen at all, which is what
    // the identity says a quiet screen looks like.
    name: "gallery_dark",
    theme: "midnight",
    view: "grid",
    selectCard: false,
  },
  {
    // A dialog floats above the room, so this one keeps the shadow and the
    // 12 px radius; everything behind it stays in the four depths.
    name: "models_dark",
    theme: "midnight",
    view: "grid",
    selectCard: false,
    open: { sidebarButton: "Models" },
  },
  {
    // The same dialog in the light theme. The README pairs the two captures so
    // the picture follows the reader's system theme instead of showing a dark
    // window inside a light page.
    name: "models_light",
    theme: "light",
    view: "grid",
    selectCard: false,
    open: { sidebarButton: "Models" },
  },
];

/* SHOTS=models_light re-shoots one capture without rewriting the rest. */
const requested = (process.env.SHOTS ?? "")
  .split(",")
  .map((name) => name.trim())
  .filter(Boolean);

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

/** No resampling. docs/brand/IMAGERY.md §8 asks for a capture at exactly 1× or
 *  2× ("no resampling in between"), so the 2× file is published as the 2× file
 *  and the README scales it in CSS. A halved 2880 → 1920 is a third scale, and
 *  the interface text comes out soft at every size it is actually shown at. */
async function verifyCapture(file) {
  const { execFile } = await import("node:child_process");
  const read = (binary, args) =>
    new Promise((done) => execFile(binary, args, (_, stdout) => done(stdout)));
  if (!existsSync("/usr/bin/sips")) return;
  const dimensions = await read("/usr/bin/sips", ["-g", "pixelWidth", "-g", "pixelHeight", file]);
  const [width, height] = [...String(dimensions).matchAll(/(pixel(?:Width|Height)): (\d+)/g)].map((m) => Number(m[2]));
  if (width !== SHOT_WIDTH * 2 || height !== SHOT_HEIGHT * 2) {
    throw new Error(`${file} is ${width} × ${height}; expected the exact 2× capture.`);
  }
}

async function waitForDevServer() {
  for (let attempt = 0; attempt < 60; attempt += 1) {
    try {
      const response = await fetch(PAGE);
      if (response.ok) return;
    } catch {
      /* not up yet */
    }
    await sleep(500);
  }
  throw new Error(`Vite never answered at ${PAGE}. Run \`pnpm dev\` first.`);
}

async function fetchJson(path, options) {
  const response = await fetch(`http://127.0.0.1:${PORT}${path}`, options);
  if (!response.ok) throw new Error(`${path} -> ${response.status}`);
  return response.json();
}

/** A very small CDP client: one socket, one pending-message table. */
function connect(wsUrl) {
  const socket = new WebSocket(wsUrl);
  const pending = new Map();
  let nextId = 0;
  const events = new Map();

  socket.addEventListener("message", (message) => {
    const payload = JSON.parse(message.data);
    if (payload.id !== undefined) {
      const entry = pending.get(payload.id);
      if (!entry) return;
      pending.delete(payload.id);
      if (payload.error) entry.reject(new Error(payload.error.message));
      else entry.resolve(payload.result);
      return;
    }
    for (const listener of events.get(payload.method) ?? []) listener(payload.params);
  });

  return new Promise((ready, fail) => {
    socket.addEventListener("open", () =>
      ready({
        send(method, params = {}) {
          const id = ++nextId;
          socket.send(JSON.stringify({ id, method, params }));
          return new Promise((res, rej) => pending.set(id, { resolve: res, reject: rej }));
        },
        once(method) {
          return new Promise((res) => {
            const listener = (payload) => {
              const set = events.get(method) ?? new Set();
              set.delete(listener);
              events.set(method, set);
              res(payload);
            };
            const set = events.get(method) ?? new Set();
            set.add(listener);
            events.set(method, set);
          });
        },
        close() {
          socket.close();
        },
      }),
    );
    socket.addEventListener("error", () => fail(new Error(`Could not open ${wsUrl}`)));
  });
}

async function main() {
  await waitForDevServer();
  await mkdir(OUT_DIR, { recursive: true });
  await rm(PROFILE, { recursive: true, force: true });

  const chrome = spawn(
    chromeBinary(),
    [
      "--headless=new",
      `--remote-debugging-port=${PORT}`,
      `--user-data-dir=${PROFILE}`,
      "--hide-scrollbars",
      "--force-color-profile=srgb",
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-features=Translate,MediaRouter",
      "about:blank",
    ],
    // Chrome is chatty on stderr (macOS display-link warnings); an unread pipe
    // fills and wedges the browser before it ever opens the CDP port.
    { stdio: "ignore" },
  );

  try {
    let pageTarget;
    for (let attempt = 0; attempt < 80 && !pageTarget; attempt += 1) {
      await sleep(250);
      try {
        const targets = await fetchJson("/json/list");
        pageTarget = targets.find((target) => target.type === "page");
      } catch {
        /* browser still starting */
      }
    }
    if (!pageTarget) throw new Error("Chrome did not expose a page target.");

    const client = await connect(pageTarget.webSocketDebuggerUrl);
    await client.send("Page.enable");
    await client.send("Runtime.enable");
    // 1440 × 900 is the desktop viewport the imagery standard names, captured
    // at 2× and published at that size.
    await client.send("Emulation.setDeviceMetricsOverride", {
      width: SHOT_WIDTH,
      height: SHOT_HEIGHT,
      deviceScaleFactor: 2,
      mobile: false,
    });

    for (const shot of shots.filter((candidate) => !requested.length || requested.includes(candidate.name))) {
      const url = `${PAGE}?theme=${encodeURIComponent(shot.theme)}&view=${encodeURIComponent(shot.view)}`;
      await client.send("Page.navigate", { url });
      await client.once("Page.loadEventFired");

      // Wait for the gallery to mount with bridge data.
      const ready = await client.send("Runtime.evaluate", {
        expression: `new Promise((done) => {
          const started = Date.now();
          const poll = () => {
            const cards = document.querySelectorAll(".grid-card");
            if (cards.length > 0) { done(cards.length); return; }
            if (Date.now() - started > 15000) { done(-1); return; }
            requestAnimationFrame(poll);
          };
          poll();
        })`,
        awaitPromise: true,
        returnByValue: true,
      });
      if (ready.result.value === -1) {
        throw new Error(`The gallery never rendered for ${shot.name}.`);
      }

      if (shot.selectCard) {
        // Selecting a card fills the inspector, which is the point of the shot.
        await client.send("Runtime.evaluate", {
          expression: `document.querySelectorAll(".grid-card")[6]?.click()`,
        });
      }

      if (shot.open?.sidebarButton) {
        const opened = await client.send("Runtime.evaluate", {
          expression: `(() => {
            const label = ${JSON.stringify(shot.open.sidebarButton)};
            const button = [...document.querySelectorAll("button.tool-btn")]
              .find((candidate) => candidate.textContent?.trim() === label);
            if (!button) return false;
            button.click();
            return true;
          })()`,
          returnByValue: true,
        });
        if (opened.result.value !== true) {
          throw new Error(`No sidebar button labelled ${shot.open.sidebarButton}.`);
        }
        // The dialog has data to load and 220 ms of entrance motion.
        await sleep(400);
        const mounted = await client.send("Runtime.evaluate", {
          expression: `Boolean(document.querySelector(".modal-container"))`,
          returnByValue: true,
        });
        if (mounted.result.value !== true) throw new Error(`Dialog did not open for ${shot.name}.`);
      }

      // Fonts and thumbnails settle; the identity motion is 90–220 ms.
      await sleep(900);

      const { data } = await client.send("Page.captureScreenshot", {
        format: "png",
        captureBeyondViewport: false,
        fromSurface: true,
      });
      const file = join(OUT_DIR, `${shot.name}.png`);
      await writeFile(file, Buffer.from(data, "base64"));
      await verifyCapture(file);
      process.stdout.write(`wrote ${file}\n`);
    }

    client.close();
  } finally {
    chrome.kill("SIGTERM");
  }
}

main().catch((error) => {
  process.stderr.write(`${error.message}\n`);
  process.exitCode = 1;
});
