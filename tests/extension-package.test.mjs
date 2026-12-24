import assert from "node:assert/strict";
import test from "node:test";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { INCLUDED, packageExtension, readManifest, sha256 } from "../scripts/package-extension.mjs";
import { readZip } from "../scripts/zip.mjs";

// `URL.pathname` keeps the leading slash and the drive letter on Windows
// (`/D:/a/...`), which `join` then turns into `D:\D:\...`.
const root = fileURLToPath(new URL("../", import.meta.url));
const manifestPath = join(root, "extension/capture/manifest.json");
const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));

/** Chrome derives the extension id from the manifest key: sha256 of the DER
 * public key, first 16 bytes, each nibble mapped to a–p. */
function extensionIdFromKey(key) {
  const digest = createHash("sha256").update(Buffer.from(key, "base64")).digest("hex");
  return [...digest.slice(0, 32)].map((nibble) => String.fromCharCode(97 + parseInt(nibble, 16))).join("");
}

test("the manifest is MV3 with a fixed key and a derived, documented id", () => {
  assert.equal(manifest.manifest_version, 3);
  const id = extensionIdFromKey(manifest.key);
  assert.match(id, /^[a-p]{32}$/);
  assert.equal(id, readFileSync(join(root, "extension/capture/extension-id.txt"), "utf8").trim());
});

test("the only network destination is loopback", () => {
  assert.deepEqual(manifest.host_permissions, ["http://127.0.0.1/*"]);
  // No broad permission sneaks in beside it.
  const everything = JSON.stringify(manifest);
  assert.ok(!everything.includes("<all_urls>"));
  assert.ok(!everything.includes("https://"));
  assert.ok(!manifest.permissions.includes("tabs"), "activeTab is enough");
});

test("the manifest version matches the minimum the endpoint accepts", () => {
  const policy = readFileSync(join(root, "src-tauri/src/capture_server/policy.rs"), "utf8");
  const minimum = policy.match(/MIN_EXTENSION_VERSION:\s*&str\s*=\s*"([^"]+)"/)?.[1];
  assert.ok(minimum, "policy.rs should declare MIN_EXTENSION_VERSION");
  assert.equal(
    manifest.version,
    minimum,
    "bump the manifest and the endpoint's minimum together so the handshake is honest",
  );
});

test("every script parses", () => {
  for (const file of ["background.js", "popup.js"]) {
    const result = spawnSync(process.execPath, ["--check", join(root, "extension/capture", file)], {
      encoding: "utf8",
    });
    assert.equal(result.status, 0, `${file}: ${result.stderr}`);
  }
});

test("packaging produces both names from identical contents with one sum file", () => {
  const out = mkdtempSync(join(tmpdir(), "omera-extension-"));
  try {
    const result = packageExtension({ outputDir: out });
    assert.equal(result.manifest.version, manifest.version);
    assert.equal(sha256(result.fixed), sha256(result.versioned), "the fixed and versioned zips hold the same build");
    assert.ok(statSync(result.fixed).size > 0);

    // The archive root is the extension itself, so "Load unpacked" needs no
    // rearranging; no macOS metadata or staging leftovers ship. The archive is
    // read back here rather than with the `unzip` binary, which Windows CI
    // does not have.
    const archive = readZip(result.fixed);
    const entries = archive.names;
    assert.ok(entries.includes("manifest.json"), entries.join(","));
    assert.ok(entries.every((entry) => !entry.startsWith("__MACOSX") && !entry.includes(".DS_Store")));
    assert.deepEqual([...entries].sort(), [...INCLUDED].sort());
    // The stored manifest is the one that was validated, byte for byte.
    assert.deepEqual(archive.read("manifest.json"), readFileSync(manifestPath));

    const sums = readFileSync(join(out, "omera-capture.zip.sha256"), "utf8").trim().split("\n");
    assert.equal(sums.length, 2);
    for (const line of sums) {
      const [hash, name] = line.split(/\s+/);
      assert.match(hash, /^[a-f0-9]{64}$/);
      assert.equal(hash, createHash("sha256").update(readFileSync(join(out, name))).digest("hex"));
    }
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});

test("a manifest that widens its reach is refused at packaging time", () => {
  const dir = mkdtempSync(join(tmpdir(), "omera-extension-bad-"));
  try {
    for (const file of INCLUDED) {
      const source = join(root, "extension/capture", file);
      const target = join(dir, file);
      mkdirSync(dirname(target), { recursive: true });
      cpSync(source, target);
    }
    const writable = join(dir, "manifest.json");
    const widened = { ...manifest, host_permissions: ["http://127.0.0.1/*", "https://*/*"] };
    writeFileSync(writable, JSON.stringify(widened));
    assert.throws(() => readManifest(dir), /host_permissions/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
