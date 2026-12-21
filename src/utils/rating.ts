import type { ImageFile } from "../types";

export const RATING_VALUES = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10] as const;
export const RATING_MAX = 10;

/** Parse the keyboard scale: 1–9 set that score, 0 clears, Shift+0 sets 10. */
export function ratingFromKey(key: string, shiftKey = false): number | null | undefined {
  if (key === "0") return shiftKey ? 10 : null;
  if (key >= "1" && key <= "9" && key.length === 1) return Number(key);
  return undefined;
}

/** Write-through value used to toggle an existing score off. */
export function ratingPatchValue(file: Pick<ImageFile, "rating"> | null | undefined, rating: number): number | null {
  if (rating === 0 || file?.rating === rating) return null;
  return Math.min(RATING_MAX, Math.max(1, Math.round(rating)));
}

/** Exact numeric score shown beside the ten-point star control. */
export function ratingLabel(file: Pick<ImageFile, "rating"> | null | undefined, unrated = "Unrated"): string {
  return file?.rating == null ? unrated : `${file.rating}/${RATING_MAX}`;
}
