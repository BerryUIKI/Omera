/** Platform checks for desktop chrome decisions.
 *
 * The desktop webview reports the host OS through `navigator.userAgent` and
 * `navigator.platform` (same source `updater.ts` and `SettingsModal.vue` use),
 * so no extra Tauri plugin or IPC round-trip is needed. Arguments are optional
 * so the helpers stay pure and testable.
 */
export function isMacOS(
  userAgent?: string,
  platform?: string,
): boolean {
  const ua = userAgent ?? (typeof navigator !== "undefined" ? navigator.userAgent : "");
  const plat = platform ?? (typeof navigator !== "undefined" ? navigator.platform : "");
  return /Mac/i.test(ua) || /Mac/i.test(plat);
}
