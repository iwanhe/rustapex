import type { CSSProperties } from "react";

import type { Theme } from "@/lib/metadata.generated";

/**
 * Themes at run time (schema 1.6, E12-002, ADR-0038). A theme is tokens only: its colours
 * become CSS custom properties on the runtime's outermost element, read by the `primary`,
 * `on-primary` and `danger` utilities and by the Tailwind palette steps the runtime draws with.
 * No CSS from metadata is ever written: a value that is not `#rrggbb` is dropped.
 */

const COLOR = /^#[0-9a-fA-F]{6}$/;

const FONTS: Record<NonNullable<Theme["font"]>, string> = {
  system: 'ui-sans-serif, system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif',
  serif: 'ui-serif, Georgia, Cambria, "Times New Roman", Times, serif',
  monospace: 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", monospace',
};

/** Tailwind radius steps (rem) per theme radius; `medium` is Tailwind's own scale. */
const RADII: Record<NonNullable<Theme["radius"]>, [string, string, string, string]> = {
  none: ["0", "0", "0", "0"],
  small: ["0.125rem", "0.1875rem", "0.25rem", "0.375rem"],
  medium: ["0.25rem", "0.375rem", "0.5rem", "0.75rem"],
  large: ["0.375rem", "0.625rem", "0.875rem", "1.25rem"],
};

/** Which palette steps each colour token takes over: the runtime's grey scale and its reds. */
const STEPS: Record<keyof Theme["colors"], string[]> = {
  primary: ["--app-primary"],
  on_primary: ["--app-on-primary"],
  danger: ["--app-danger", "--color-rose-600", "--color-rose-700"],
  surface: ["--color-white"],
  background: ["--color-slate-50", "--color-slate-100"],
  border: ["--color-slate-200", "--color-slate-300"],
  muted: ["--color-slate-400", "--color-slate-500", "--color-slate-600"],
  text: ["--color-slate-700", "--color-slate-800", "--color-slate-900"],
};

/** Whether `value` is a colour token the runtime accepts. */
export function isColor(value: unknown): value is string {
  return typeof value === "string" && COLOR.test(value);
}

/**
 * The inline style that applies `theme`, or `undefined` for the built-in look. Only known
 * tokens with valid values are written, so a theme can never smuggle CSS in.
 */
export function themeStyle(theme: Theme | null | undefined): CSSProperties | undefined {
  if (!theme) return undefined;
  const style: Record<string, string> = {};
  for (const [token, properties] of Object.entries(STEPS) as [keyof Theme["colors"], string[]][]) {
    const value = theme.colors?.[token];
    if (!isColor(value)) continue;
    for (const property of properties) style[property] = value.toLowerCase();
  }
  const font = theme.font && Object.hasOwn(FONTS, theme.font) ? FONTS[theme.font] : undefined;
  if (font) {
    style.fontFamily = font;
    style["--font-sans"] = font;
  }
  const radius = theme.radius && Object.hasOwn(RADII, theme.radius) ? RADII[theme.radius] : undefined;
  if (radius) {
    ["--radius-sm", "--radius-md", "--radius-lg", "--radius-xl"].forEach((property, i) => {
      style[property] = radius[i];
    });
  }
  const background = theme.colors?.background;
  const text = theme.colors?.text;
  if (isColor(background)) style.backgroundColor = background.toLowerCase();
  if (isColor(text)) style.color = text.toLowerCase();
  return style as CSSProperties;
}
