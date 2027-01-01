export type Appearance = "system" | "midnight" | "light";
export type AppTheme = Appearance | `jade-${Appearance}` | "graphite" | "violet";

export function normalizeTheme(value?: string | null): AppTheme {
  switch (value) {
    case "system": case "light": case "graphite": case "violet":
    case "jade-system": case "jade-light": case "jade-midnight":
      return value;
    default:
      return "midnight";
  }
}

let detach: (() => void) | undefined;

export function applyTheme(theme: AppTheme): void {
  detach?.();
  detach = undefined;
  const root = document.documentElement;
  const appearance = theme.replace(/^jade-/, "");
  const query = appearance === "system" ? window.matchMedia("(prefers-color-scheme: light)") : null;
  function paint() {
    const light = query ? query.matches : appearance === "light";
    root.dataset.themeSetting = theme;
    root.dataset.palette = theme.startsWith("jade-") ? "jade" : "classic";
    root.dataset.theme = query ? (light ? "light" : "midnight") : appearance;
    root.dataset.omTheme = light ? "light" : "dark";
    root.style.colorScheme = root.dataset.omTheme;
  }
  paint();
  if (query) {
    query.addEventListener("change", paint);
    detach = () => query.removeEventListener("change", paint);
  }
}
