import type { ImageFile } from "../types";
import type { StackDisplayMap } from "./stack";

export class GalleryPages {
  private source: ImageFile[] | null = null;
  private ids = new Set<number | string>();
  private stacks = new Map<string, number>();

  append(
    files: ImageFile[],
    incoming: ImageFile[],
    summaries: StackDisplayMap,
    expanded: Set<string>,
  ): boolean {
    if (this.source !== files) {
      this.source = files;
      this.ids.clear();
      this.stacks.clear();
      files.forEach((file, index) => {
        this.ids.add(file.id ?? file.path);
        if (file.stack_id) this.stacks.set(file.stack_id, index);
      });
    }
    let replaced = false;
    for (const file of incoming) {
      const key = file.id ?? file.path;
      if (this.ids.has(key)) continue;
      this.ids.add(key);
      const stack = file.stack_id;
      if (stack && !expanded.has(stack) && (summaries[stack]?.count ?? 1) > 1) {
        const index = this.stacks.get(stack);
        if (index !== undefined) {
          if (file.id === summaries[stack]?.heroId) {
            files[index] = file;
            replaced = true;
          }
          continue;
        }
      }
      if (stack) this.stacks.set(stack, files.length);
      files.push(file);
    }
    return replaced;
  }
}

// Reserve the same caption and border space in both virtual layouts.
export const CARD_INFO_HEIGHT = 44;

export interface GeometryItem {
  file: ImageFile;
  index: number;
  top: number;
  left: number;
  width: number;
  height: number;
  imageHeight: number;
  column: number;
}

export function visibleWaterfallItems(
  columns: GeometryItem[][],
  top: number,
  bottom: number,
): GeometryItem[] {
  const visible: GeometryItem[] = [];
  for (const column of columns) {
    let low = 0;
    let high = column.length;
    while (low < high) {
      const mid = (low + high) >>> 1;
      if (column[mid].top + column[mid].height < top) low = mid + 1;
      else high = mid;
    }
    for (let index = low; index < column.length; index++) {
      const item = column[index];
      if (item.top > bottom) break;
      visible.push(item);
    }
  }
  return visible.sort((a, b) => a.index - b.index);
}

// Fenwick tree of corrections to estimated heights. New rows start at zero
// correction even when the preceding rows were measured before a page append.
class ColumnOffsets {
  private tree = [0];

  before(count: number) {
    let total = 0;
    for (let i = count; i > 0; i -= i & -i) total += this.tree[i];
    return total;
  }

  append() {
    const i = this.tree.length;
    this.tree.push(this.before(i - 1) - this.before(i - (i & -i)));
  }

  adjust(row: number, delta: number) {
    for (let i = row + 1; i < this.tree.length; i += i & -i) this.tree[i] += delta;
  }
}

function previewHeight(width: number, ratio: number) {
  return Math.max(96, Math.round(width * Math.min(2.5, ratio)));
}

/** Reuse geometry for in-place page appends; replacements/layout changes reset it. */
export class WaterfallGeometry {
  private source: ImageFile[] | null = null;
  private key = "";
  items: GeometryItem[] = [];
  columns: GeometryItem[][] = [];
  private heights: number[] = [];
  private offsets: ColumnOffsets[] = [];
  private ratios = new WeakMap<ImageFile, number>();
  private rows: number[] = [];
  private gap = 0;
  height = 0;

  measure(file: ImageFile, index: number, width: number, height: number): boolean {
    if (file.metadata?.width && file.metadata.height) return false;
    if (!(width > 0 && height > 0) || this.ratios.has(file)) return false;
    const ratio = height / width;
    this.ratios.set(file, ratio);
    const item = this.items[index];
    if (item?.file !== file) return false;
    const delta = previewHeight(item.width, ratio) - item.imageHeight;
    if (!delta) return false;
    item.imageHeight += delta;
    item.height += delta;
    this.offsets[item.column].adjust(this.rows[index], delta);
    this.heights[item.column] += delta;
    this.height = Math.max(...this.heights) - this.gap;
    return true;
  }

  update(
    files: ImageFile[],
    columns: number,
    width: number,
    gap: number,
    offset = 0,
  ): this {
    const key = `${columns}:${width}:${gap}:${offset}`;
    if (files !== this.source || key !== this.key || files.length < this.items.length) {
      this.source = files;
      this.key = key;
      this.items = [];
      this.gap = gap;
      this.rows = [];
      this.offsets = Array.from({ length: columns }, () => new ColumnOffsets());
      this.columns = Array.from({ length: columns }, () => []);
      this.heights = Array(columns).fill(0);
    }
    for (let index = this.items.length; index < files.length; index++) {
      const file = files[index];
      const column = this.heights.indexOf(Math.min(...this.heights));
      const { width: w, height: h } = file.metadata ?? {};
      const ratio = w && h && w > 0 && h > 0 ? h / w : this.ratios.get(file) ?? 1;
      const imageHeight = previewHeight(width, ratio);
      const row = this.columns[column].length;
      this.rows.push(row);
      const offsets = this.offsets[column];
      const base = this.heights[column] - offsets.before(row);
      offsets.append();
      const item: GeometryItem = {
        file,
        index,
        get top() { return base + offsets.before(row); },
        left: offset + column * (width + gap),
        width,
        height: imageHeight + CARD_INFO_HEIGHT,
        imageHeight,
        column,
      };
      this.items.push(item);
      this.columns[column].push(item);
      this.heights[column] += item.height + gap;
    }
    this.height = Math.max(0, ...this.heights) - (files.length ? gap : 0);
    return this;
  }
}
