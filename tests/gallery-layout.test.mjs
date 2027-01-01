import assert from "node:assert/strict";
import test from "node:test";

import { calculateGalleryColumns, calculateGalleryTrackOffset } from "../src/utils/gallery-layout.ts";

test("adds and removes fixed-width columns as the gallery changes width", () => {
  assert.equal(calculateGalleryColumns(520, 200, 16), 2);
  assert.equal(calculateGalleryColumns(800, 200, 16), 3);
  assert.equal(calculateGalleryColumns(1080, 200, 16), 5);
});

test("keeps at least one column before measurement or in a narrow viewport", () => {
  assert.equal(calculateGalleryColumns(0, 200, 16), 1);
  assert.equal(calculateGalleryColumns(-100, 200, 16), 1);
  assert.equal(calculateGalleryColumns(120, 200, 16), 1);
  assert.equal(calculateGalleryColumns(Number.NaN, 200, 16), 1);
  assert.equal(calculateGalleryColumns(Number.POSITIVE_INFINITY, 200, 16), 1);
});

test("handles exact column fit boundaries and zero gap", () => {
  // Exactly 3 columns: 3 * 200 + 2 * 16 = 632
  assert.equal(calculateGalleryColumns(632, 200, 16), 3);
  // Just 1px below 3 columns: 631
  assert.equal(calculateGalleryColumns(631, 200, 16), 2);
  // Zero gap: 800 / 200 = 4 columns
  assert.equal(calculateGalleryColumns(800, 200, 0), 4);
  // Ultra-wide 4K display: 3840 width, 200 card, 16 gap -> floor((3840+16)/(216)) = 17
  assert.equal(calculateGalleryColumns(3840, 200, 16), 17);
});

test("calculates symmetrical track offset to center fixed-width columns and eliminate right gaps", () => {
  // 1000px container, 200px cards, 16px gap -> 4 cols (track = 4*200 + 3*16 = 848)
  // leftover = 152px -> offset = 76px left, 76px right
  assert.equal(calculateGalleryTrackOffset(1000, 4, 200, 16), 76);

  // Exact fit: 3 cols at 200px + 2*16 = 632px -> offset = 0
  assert.equal(calculateGalleryTrackOffset(632, 3, 200, 16), 0);

  // Narrow viewport smaller than 1 card: 150px container, 1 col at 200px -> offset = 0 (no negative shift)
  assert.equal(calculateGalleryTrackOffset(150, 1, 200, 16), 0);

  // Zero / negative / non-finite inputs return 0 safely
  assert.equal(calculateGalleryTrackOffset(0, 1, 200, 16), 0);
  assert.equal(calculateGalleryTrackOffset(-100, 1, 200, 16), 0);
  assert.equal(calculateGalleryTrackOffset(Number.NaN, 1, 200, 16), 0);
});

test("VirtualGrid enforces fixed card width and centered alignment across Grid and Masonry", async () => {
  const fs = await import("node:fs/promises");
  const gridSource = await fs.readFile(new URL("../src/components/VirtualGrid.vue", import.meta.url), "utf8");

  // 1. Preserves fixed card width per AGENTS.md performance rule (no stretching cards)
  assert.match(gridSource, /itemWidth\s*=\s*computed\(\(\)\s*=>\s*\{[^}]*Math\.min\(props\.itemMinWidth,\s*containerWidth\.value\)/s);

  // 2. Computes horizontalOffset from calculateGalleryTrackOffset
  assert.match(gridSource, /horizontalOffset\s*=\s*computed\(\(\)\s*=>\s*\{\s*return calculateGalleryTrackOffset/);

  // 3. Grid mode uses safe center to center column tracks symmetrically without right voids
  assert.match(gridSource, /justifyContent:\s*layout === ["']grid["'] \? ["']safe center["'] : undefined/);
  assert.match(gridSource, /\.virtual-content\s*\{[^}]*justify-content:\s*safe center;/s);

  // 4. Masonry mode passes horizontalOffset to WaterfallGeometry
  assert.match(gridSource, /geometry\.update\([^)]*horizontalOffset\.value[^)]*\)/);
  const stateSource = await fs.readFile(new URL("../src/utils/gallery-state.ts", import.meta.url), "utf8");
  assert.match(stateSource, /left:\s*offset \+ column \* \(width \+ gap\)/);
});



test("waterfall bounds tall previews and reserves the shared caption height", async () => {
  const { CARD_INFO_HEIGHT, WaterfallGeometry, visibleWaterfallItems } =
    await import("../src/utils/gallery-state.ts");
  const files = [100, 10000, 0, 5].map(height => ({ metadata: { width: 100, height } }));
  const layout = new WaterfallGeometry().update(files, 2, 200, 12);
  assert.deepEqual(layout.items.map(item => item.imageHeight), [200, 500, 200, 96]);
  assert.equal(layout.items[2].top, 200 + CARD_INFO_HEIGHT + 12);
  assert.equal(layout.items[3].top, 2 * (200 + CARD_INFO_HEIGHT + 12));
  assert.deepEqual(visibleWaterfallItems(layout.columns, 530, 536).map(item => item.index), [1, 3]);
});

test("measured waterfall offsets survive page appends and zoom without touching file metadata", async () => {
  const { WaterfallGeometry, visibleWaterfallItems } = await import("../src/utils/gallery-state.ts");
  const files = Array.from({ length: 3 }, () => ({ metadata: null }));
  const layout = new WaterfallGeometry().update(files, 1, 200, 12);
  assert.ok(layout.measure(files[1], 1, 200, 300));
  assert.equal(layout.measure(files[1], 1, 400, 600), false);
  files.push({ metadata: null }, { metadata: { width: 400, height: 200 } });
  layout.update(files, 1, 200, 12);
  assert.equal(layout.measure(files[4], 4, 300, 300), false);
  assert.ok(layout.measure(files[0], 0, 400, 200));
  assert.deepEqual(layout.items.map(item => item.top), [0, 156, 512, 768, 1024]);
  assert.equal(layout.height, 1168);
  assert.equal(visibleWaterfallItems(layout.columns, 514, 516)[0].index, 2);
  layout.update(files, 2, 300, 12);
  assert.equal(layout.items[1].imageHeight, 450);
  assert.equal(files[1].metadata, null);
});
