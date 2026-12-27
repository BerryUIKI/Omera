// A small, dependency-free ZIP writer and reader.
//
// The release packaging and its test must run on every CI platform, and neither
// Windows nor a minimal Linux image guarantees the `zip`/`unzip` binaries. This
// writes a standard ZIP (deflate, with the UTF-8 name flag) and reads back the
// entries a test needs to assert, using only `node:zlib`.

import { crc32, deflateRawSync, inflateRawSync } from "node:zlib";
import { readFileSync, writeFileSync } from "node:fs";

/** MS-DOS time and date, as ZIP stores them: local time, 2-second resolution. */
function dosTime(date) {
  return {
    time:
      (date.getHours() << 11) | (date.getMinutes() << 5) | Math.floor(date.getSeconds() / 2),
    date:
      ((Math.max(date.getFullYear(), 1980) - 1980) << 9) |
      ((date.getMonth() + 1) << 5) |
      date.getDate(),
  };
}

/**
 * Write `entries` — `{ name, data }` with either a Buffer or a path — to a zip.
 *
 * Entries are written in the order given, all with the same timestamp, so two
 * builds of the same files produce identical bytes and the same SHA-256.
 */
export function writeZip(target, entries, { modified = new Date() } = {}) {
  const { time, date } = dosTime(modified);
  const locals = [];
  const central = [];
  let offset = 0;

  for (const entry of entries) {
    const name = Buffer.from(entry.name, "utf8");
    const raw = Buffer.isBuffer(entry.data) ? entry.data : readFileSync(entry.data);
    const compressed = deflateRawSync(raw, { level: 9 });
    const checksum = crc32(raw) >>> 0;
    // A Unix mode (for example 0o755 for an executable) switches the entry to
    // Unix "made by" and stores the mode in the external attributes, so unzip
    // on macOS/Linux restores the executable bit instead of writing 0644.
    const unix = entry.mode !== undefined;
    const externalAttributes = unix ? (((0o100000 | (entry.mode & 0o7777)) << 16) >>> 0) : 0;

    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4); // version needed
    local.writeUInt16LE(0x0800, 6); // UTF-8 names
    local.writeUInt16LE(8, 8); // deflate
    local.writeUInt16LE(time, 10);
    local.writeUInt16LE(date, 12);
    local.writeUInt32LE(checksum, 14);
    local.writeUInt32LE(compressed.length, 18);
    local.writeUInt32LE(raw.length, 22);
    local.writeUInt16LE(name.length, 26);
    local.writeUInt16LE(0, 28);
    locals.push(local, name, compressed);

    const header = Buffer.alloc(46);
    header.writeUInt32LE(0x02014b50, 0);
    header.writeUInt16LE(unix ? (3 << 8) | 20 : 20, 4); // version made by
    header.writeUInt16LE(20, 6); // version needed
    header.writeUInt16LE(0x0800, 8);
    header.writeUInt16LE(8, 10);
    header.writeUInt16LE(time, 12);
    header.writeUInt16LE(date, 14);
    header.writeUInt32LE(checksum, 16);
    header.writeUInt32LE(compressed.length, 20);
    header.writeUInt32LE(raw.length, 24);
    header.writeUInt16LE(name.length, 28);
    // Extra, comment, disk number and internal attributes are zero.
    header.writeUInt32LE(externalAttributes, 38);
    header.writeUInt32LE(offset, 42);
    central.push(header, name);

    offset += local.length + name.length + compressed.length;
  }

  const directory = Buffer.concat(central);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(offset, 16);
  writeFileSync(target, Buffer.concat([...locals, directory, end]));
}

/** Read a zip's entry names, and optionally one entry's bytes. */
export function readZip(path) {
  const buffer = readFileSync(path);
  // Locate the end-of-central-directory record; the comment is at most 64 KiB.
  let end = -1;
  for (let index = buffer.length - 22; index >= Math.max(0, buffer.length - 65558); index--) {
    if (buffer.readUInt32LE(index) === 0x06054b50) {
      end = index;
      break;
    }
  }
  if (end < 0) throw new Error(`${path} is not a zip archive`);
  const count = buffer.readUInt16LE(end + 10);
  let cursor = buffer.readUInt32LE(end + 16);
  const entries = [];
  for (let index = 0; index < count; index++) {
    if (buffer.readUInt32LE(cursor) !== 0x02014b50)
      throw new Error(`${path} has a corrupt central directory`);
    const method = buffer.readUInt16LE(cursor + 10);
    const compressedSize = buffer.readUInt32LE(cursor + 20);
    const nameLength = buffer.readUInt16LE(cursor + 28);
    const extraLength = buffer.readUInt16LE(cursor + 30);
    const commentLength = buffer.readUInt16LE(cursor + 32);
    const madeBy = buffer.readUInt16LE(cursor + 4);
    const externalAttributes = buffer.readUInt32LE(cursor + 38);
    const localOffset = buffer.readUInt32LE(cursor + 42);
    const name = buffer
      .subarray(cursor + 46, cursor + 46 + nameLength)
      .toString("utf8");
    const mode = madeBy >> 8 === 3 ? (externalAttributes >>> 16) & 0o7777 : null;
    entries.push({ name, method, compressedSize, localOffset, mode });
    cursor += 46 + nameLength + extraLength + commentLength;
  }
  return {
    names: entries.map((entry) => entry.name),
    mode(name) {
      const entry = entries.find((candidate) => candidate.name === name);
      if (!entry) throw new Error(`${name} is not in ${path}`);
      return entry.mode;
    },
    read(name) {
      const entry = entries.find((candidate) => candidate.name === name);
      if (!entry) throw new Error(`${name} is not in ${path}`);
      const local = entry.localOffset;
      const nameLength = buffer.readUInt16LE(local + 26);
      const extraLength = buffer.readUInt16LE(local + 28);
      const start = local + 30 + nameLength + extraLength;
      const data = buffer.subarray(start, start + entry.compressedSize);
      return entry.method === 0 ? Buffer.from(data) : inflateRawSync(data);
    },
  };
}
