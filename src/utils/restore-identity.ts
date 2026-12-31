/**
 * Classify restore failures that concern library identity.
 *
 * The storage layer refuses to restore a backup from another library and
 * reports a legacy backup without an identity as unverified. The UI uses this
 * classification to ask for explicit confirmation or to explain the refusal.
 */
export type RestoreIdentityIssue = "library_mismatch" | "unverified" | null;

export const LIBRARY_MISMATCH_CODE = "LIBRARY_MISMATCH";
export const RESTORE_UNVERIFIED_CODE = "RESTORE_UNVERIFIED";

export function restoreIdentityIssue(error: unknown): RestoreIdentityIssue {
  const raw = String(error ?? "");
  if (raw.includes(`[${LIBRARY_MISMATCH_CODE}]`)) return "library_mismatch";
  if (raw.includes(`[${RESTORE_UNVERIFIED_CODE}]`)) return "unverified";
  return null;
}

/**
 * Whether a snapshot manifest's recorded library id matches the active
 * library. A snapshot without a recorded id is "unverified", never a match.
 */
export function snapshotLibraryStatus(
  snapshotLibraryId: string | null | undefined,
  activeLibraryId: string | null | undefined,
): "match" | "mismatch" | "unverified" {
  if (!snapshotLibraryId || !snapshotLibraryId.trim()) return "unverified";
  if (!activeLibraryId || !activeLibraryId.trim()) return "unverified";
  return snapshotLibraryId.trim().toLowerCase() === activeLibraryId.trim().toLowerCase()
    ? "match"
    : "mismatch";
}
