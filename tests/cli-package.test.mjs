import assert from "node:assert/strict";
import test from "node:test";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  CLI_ARCHIVE_PATTERN,
  CLI_TARGETS,
  cliArchiveName,
  cliVersionFromOutput,
  packageCli,
  verifyBinaryVersion,
} from "../scripts/package-cli.mjs";
import { readZip, writeZip } from "../scripts/zip.mjs";

const version = JSON.parse(readFileSync("package.json", "utf8")).version;

test("every published desktop target has one omera-cli archive name", () => {
  assert.deepEqual(Object.keys(CLI_TARGETS).sort(), [
    "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
  ]);
  const names = Object.keys(CLI_TARGETS).map((target) => cliArchiveName(version, target));
  assert.deepEqual(names, [
    `omera-cli-${version}-windows-x64.zip`,
    `omera-cli-${version}-macos-aarch64.zip`,
    `omera-cli-${version}-linux-x64.zip`,
  ]);
  for (const name of names) assert.match(name, CLI_ARCHIVE_PATTERN);
  assert.throws(() => cliArchiveName(version, "x86_64-apple-darwin"), /Unsupported/);
  assert.throws(() => cliArchiveName("latest", "aarch64-apple-darwin"), /Invalid release version/);
});

test("the archive carries the binary with its executable bit and the license", () => {
  const dir = mkdtempSync(join(tmpdir(), "omera-cli-package-"));
  try {
    const binary = join(dir, CLI_TARGETS["x86_64-unknown-linux-gnu"].binary);
    writeFileSync(binary, "synthetic cli bytes");
    const result = packageCli({
      target: "x86_64-unknown-linux-gnu",
      version,
      binary,
      outputDir: dir,
      checkVersion: false,
    });
    assert.equal(result.archive, join(dir, `omera-cli-${version}-linux-x64.zip`));
    const archive = readZip(result.archive);
    assert.deepEqual(archive.names, ["omera-cli", "LICENSE"]);
    assert.equal(archive.read("omera-cli").toString("utf8"), "synthetic cli bytes");
    assert.deepEqual(archive.read("LICENSE"), readFileSync("LICENSE"));
    assert.equal(archive.mode("omera-cli"), 0o755);
    assert.equal(archive.mode("LICENSE"), 0o644);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("the Windows archive uses omera-cli.exe", () => {
  const dir = mkdtempSync(join(tmpdir(), "omera-cli-package-win-"));
  try {
    const binary = join(dir, "omera-cli.exe");
    writeFileSync(binary, "MZ synthetic");
    const result = packageCli({
      target: "x86_64-pc-windows-msvc",
      version,
      binary,
      outputDir: dir,
      checkVersion: false,
    });
    assert.deepEqual(readZip(result.archive).names, ["omera-cli.exe", "LICENSE"]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("packaging refuses a binary that is missing or reports a different version", () => {
  const dir = mkdtempSync(join(tmpdir(), "omera-cli-package-bad-"));
  try {
    assert.throws(
      () => packageCli({ target: "aarch64-apple-darwin", binary: join(dir, "absent"), outputDir: dir }),
      /Missing omera-cli binary/,
    );
    const binary = join(dir, "omera-cli");
    writeFileSync(binary, "synthetic");
    assert.throws(
      () => packageCli({ target: "aarch64-apple-darwin", binary, outputDir: dir, run: () => ({ status: 0, stdout: '{"data":{"cli_version":"0.0.1"}}' }) }),
      /reports version 0\.0\.1, expected workspace version/,
    );
    assert.throws(
      () => packageCli({ target: "aarch64-apple-darwin", binary, outputDir: dir, run: () => ({ status: 1, stderr: "boom" }) }),
      /--json --version failed/,
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("version parsing reads the JSON envelope and rejects other output", () => {
  assert.equal(cliVersionFromOutput(`{"schema_version":1,"ok":true,"data":{"cli_version":"${version}","app_version":"${version}"}}`), version);
  assert.throws(() => cliVersionFromOutput(`omera-cli ${version}`), /did not print JSON/);
  assert.throws(() => cliVersionFromOutput('{"ok":true,"data":{}}'), /did not report cli_version/);
  const reported = verifyBinaryVersion("omera-cli", version, () => ({
    status: 0,
    stdout: `{"data":{"cli_version":"${version}"}}`,
  }));
  assert.equal(reported, version);
});

test("zip entries keep an explicit Unix mode only when asked", () => {
  const dir = mkdtempSync(join(tmpdir(), "omera-zip-mode-"));
  try {
    const archive = join(dir, "plain.zip");
    writeZip(archive, [{ name: "file.txt", data: Buffer.from("x") }]);
    assert.equal(readZip(archive).mode("file.txt"), null);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
