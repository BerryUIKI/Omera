// Package the omera-cli binary as signed release archives.
//
// The CLI is not an installer: `update-signing.mjs` keeps the Tauri updater
// path restricted to installer extensions, and `release-update-assets.mjs`
// asserts exactly the three platform installers. The CLI archives therefore
// get their own upload and verification step, but reuse the same pinned
// Minisign key and streaming verifier (`verify-update`) as the installers.
//
// Usage:
//   node scripts/package-cli.mjs --check                     # build-free check + local package
//   node scripts/package-cli.mjs --check --target <triple>   # package a cross-compiled binary
//   node scripts/package-cli.mjs --upload --target <triple> [--binary <path>]
//   node scripts/package-cli.mjs --verify <download-directory>
//
// Produces, per target:
//   omera-cli-<version>-<platform>.zip
//   omera-cli-<version>-<platform>.zip.minisig
//
// The archive root holds `omera-cli` (`omera-cli.exe` on Windows) with the
// executable bit set on Unix and `LICENSE`, so unzipping yields a runnable
// binary with no rearranging.

import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { readCurrentVersions } from "./bump-version.mjs";
import { requireDraftRelease } from "./release-preflight.mjs";
import { publicKeyFile, signReleaseFiles, verifyAssets } from "./update-signing.mjs";
import { readZip, writeZip } from "./zip.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const licensePath = join(root, "LICENSE");
const outputDir = join(root, "dist-cli");

export const CLI_TARGETS = {
  "x86_64-pc-windows-msvc": { platform: "windows-x64", binary: "omera-cli.exe" },
  "aarch64-apple-darwin": { platform: "macos-aarch64", binary: "omera-cli" },
  "x86_64-unknown-linux-gnu": { platform: "linux-x64", binary: "omera-cli" },
};

export const CLI_ARCHIVE_PATTERN = /^omera-cli-\d+\.\d+\.\d+-(?:windows-x64|macos-aarch64|linux-x64)\.zip$/;
const ZIP_EPOCH = new Date(Date.UTC(2026, 0, 1, 0, 0, 0));

export function hostTarget() {
  if (process.platform === "win32") return "x86_64-pc-windows-msvc";
  if (process.platform === "darwin") return process.arch === "arm64" ? "aarch64-apple-darwin" : null;
  if (process.platform === "linux") return "x86_64-unknown-linux-gnu";
  return null;
}

export function cliArchiveName(version, target) {
  const entry = CLI_TARGETS[target];
  if (!entry) throw new Error(`Unsupported omera-cli release target: ${target}`);
  if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error(`Invalid release version: ${version}`);
  return `omera-cli-${version}-${entry.platform}.zip`;
}

/** Extract the CLI version from `omera-cli --json --version` output. */
export function cliVersionFromOutput(stdout) {
  let parsed;
  try {
    parsed = JSON.parse(stdout);
  } catch {
    throw new Error("omera-cli --json --version did not print JSON");
  }
  const version = parsed?.data?.cli_version;
  if (typeof version !== "string" || !/^\d+\.\d+\.\d+$/.test(version))
    throw new Error("omera-cli --json --version did not report cli_version");
  return version;
}

/** Run the built binary and require it to report the workspace version. */
export function verifyBinaryVersion(binary, expectedVersion, run = defaultRunner) {
  const result = run(binary, ["--json", "--version"]);
  if (result.error || result.status !== 0)
    throw new Error(`omera-cli --json --version failed: ${result.error?.message || result.stderr || result.status}`);
  const reported = cliVersionFromOutput(result.stdout || "");
  if (reported !== expectedVersion)
    throw new Error(`omera-cli reports version ${reported}, expected workspace version ${expectedVersion}`);
  return reported;
}

function defaultRunner(binary, args) {
  return spawnSync(binary, args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
}

export function defaultBinaryPath(target) {
  const entry = CLI_TARGETS[target];
  if (!entry) throw new Error(`Unsupported omera-cli release target: ${target}`);
  const versioned = join(root, "target", target, "release", entry.binary);
  if (existsSync(versioned)) return versioned;
  // A plain `cargo build -p omera-cli --release` on the host writes to
  // target/release; the release workflow builds with --target and uses the
  // versioned directory above. CI's packaging check may use a debug build.
  if (target === hostTarget()) {
    const release = join(root, "target", "release", entry.binary);
    if (existsSync(release)) return release;
    return join(root, "target", "debug", entry.binary);
  }
  return versioned;
}

/**
 * Zip the binary and LICENSE into the versioned archive for one target.
 * `checkVersion` runs the binary; pass `false` only in tests with dummy bytes.
 */
export function packageCli(options = {}) {
  const target = options.target || hostTarget();
  const entry = CLI_TARGETS[target];
  if (!entry) throw new Error(`Unsupported omera-cli release target: ${target}`);
  const version = options.version || readCurrentVersions().packageJson;
  const binary = resolve(options.binary || defaultBinaryPath(target));
  const out = options.outputDir || outputDir;
  if (!existsSync(binary) || !statSync(binary).isFile())
    throw new Error(`Missing omera-cli binary for ${target}: ${binary}`);
  if (options.checkVersion !== false) verifyBinaryVersion(binary, version, options.run);

  const archive = join(out, cliArchiveName(version, target));
  mkdirSync(out, { recursive: true });
  rmSync(archive, { force: true });
  writeZip(
    archive,
    [
      { name: entry.binary, data: binary, mode: 0o755 },
      { name: "LICENSE", data: licensePath, mode: 0o644 },
    ],
    { modified: ZIP_EPOCH },
  );
  return { archive, binary, target, version };
}

function upload(target, binary) {
  const env = { ...process.env };
  if (!env.RELEASE_TAG || !env.GITHUB_REPOSITORY)
    throw new Error("A release tag and GITHUB_REPOSITORY are required to upload");
  requireDraftRelease(env);
  const result = packageCli({ target, binary });
  signReleaseFiles([result.archive], env, publicKeyFile, /\.zip$/);
  const uploadEnv = { ...env };
  delete uploadEnv.OMERA_UPDATE_SIGNING_KEY;
  delete uploadEnv.OMERA_UPDATE_SIGNING_PASSWORD;
  const uploaded = spawnSync(
    "gh",
    ["release", "upload", env.RELEASE_TAG, result.archive, `${result.archive}.minisig`, "--clobber", "--repo", env.GITHUB_REPOSITORY],
    { env: uploadEnv, stdio: "inherit" },
  );
  if (uploaded.error || uploaded.status !== 0) throw new Error("Signed omera-cli upload failed");
  console.log(`Uploaded ${basename(result.archive)} and its .minisig signature`);
}

function verify(dir, version = readCurrentVersions().packageJson) {
  const directory = resolve(dir);
  const archives = [];
  for (const target of Object.keys(CLI_TARGETS)) {
    const archive = join(directory, cliArchiveName(version, target));
    if (!existsSync(archive)) throw new Error(`Missing omera-cli archive for ${target}: ${basename(archive)}`);
    if (!existsSync(`${archive}.minisig`)) throw new Error(`Missing signature for ${basename(archive)}`);
    archives.push(archive);
  }
  verifyAssets(archives);
  console.log(`Verified ${archives.length} signed omera-cli archives for v${version}`);
  return archives;
}

function check(options = {}) {
  const target = options.target || hostTarget();
  if (!target) throw new Error("Unsupported host platform for omera-cli packaging");
  const version = readCurrentVersions().packageJson;
  if (new Set(Object.values(CLI_TARGETS).map((entry) => entry.platform)).size !== 3)
    throw new Error("Expected exactly three omera-cli release platforms");
  const scratch = mkdtempSync(join(tmpdir(), "omera-cli-package-"));
  try {
    const result = packageCli({ target, binary: options.binary, version, outputDir: scratch, run: options.run });
    if (!CLI_ARCHIVE_PATTERN.test(basename(result.archive)))
      throw new Error(`Unexpected archive name: ${basename(result.archive)}`);
    const archive = readZip(result.archive);
    const entry = CLI_TARGETS[target];
    if (!archive.names.includes(entry.binary) || !archive.names.includes("LICENSE"))
      throw new Error(`Archive ${basename(result.archive)} is missing expected entries`);
    if (process.platform !== "win32" && archive.mode(entry.binary) !== 0o755)
      throw new Error(`Archive ${basename(result.archive)} lost the executable bit on ${entry.binary}`);
    console.log(`Packaged omera-cli ${version} for ${entry.platform}: ${basename(result.archive)}`);
    return result;
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const args = process.argv.slice(2);
    const option = (name) => {
      const index = args.indexOf(name);
      return index >= 0 ? args[index + 1] : undefined;
    };
    const target = option("--target");
    if (args.includes("--check")) {
      check({ target, binary: option("--binary") });
    } else if (args.includes("--upload")) {
      upload(target || hostTarget(), option("--binary"));
    } else if (args.includes("--verify")) {
      const index = args.indexOf("--verify");
      if (!args[index + 1]) throw new Error("--verify requires a download directory");
      verify(args[index + 1]);
    } else {
      throw new Error("Usage: package-cli.mjs --check [--target <triple>] [--binary <path>] | --upload --target <triple> [--binary <path>] | --verify <download-directory>");
    }
  } catch (error) {
    console.error(error.message || error);
    process.exitCode = 1;
  }
}
