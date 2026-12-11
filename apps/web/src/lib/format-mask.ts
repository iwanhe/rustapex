/**
 * Number format masks in the browser (E04-007).
 *
 * The server formats values for display and parses submitted text strictly; this module only
 * reads masked numbers well enough for instant client-side validation. Masks: `9`, `0`, `G`
 * (group separator), `D` (decimal separator) with separators from the application locale,
 * or literal `,` and `.`; an optional `FM` prefix.
 */

export interface Separators {
  group: string;
  decimal: string;
}

/** Languages that write `1.234,5`; the same list as the server's. */
const DOT_GROUP_LANGUAGES = new Set([
  "id", "de", "es", "it", "pt", "nl", "tr", "da", "el", "ro", "hr", "sl", "sr", "vi", "is",
]);

export function separatorsFor(locale: string | null | undefined): Separators {
  const language = (locale ?? "").split(/[-_]/)[0].toLowerCase();
  return DOT_GROUP_LANGUAGES.has(language) ? { group: ".", decimal: "," } : { group: ",", decimal: "." };
}

export function isNumberMask(mask: string | null | undefined): mask is string {
  return !!mask && /^(fm)?[90GD,.]+$/i.test(mask) && /[90]/.test(mask);
}

/** Separators a number mask uses: the locale's for `G`/`D`, literal ones otherwise. */
export function maskSeparators(mask: string, locale: string | null | undefined): Separators {
  const body = mask.replace(/^fm/i, "");
  return /[GD]/.test(body) ? separatorsFor(locale) : { group: ",", decimal: "." };
}

/**
 * Reads a masked number (`1.234.567,50` under `id-ID`) as canonical decimal text
 * (`1234567.50`). Returns `null` when the text is not a number in that format.
 */
export function parseMaskedNumber(
  mask: string,
  input: string,
  locale: string | null | undefined,
): string | null {
  const { group, decimal } = maskSeparators(mask, locale);
  let text = input.trim();
  let sign = "";
  if (text.startsWith("-")) {
    sign = "-";
    text = text.slice(1).trim();
  }
  const parts = text.split(decimal);
  if (parts.length > 2) return null;
  const integer = parts[0].split(group).join("");
  const fraction = parts[1] ?? "";
  if (!/^\d+$/.test(integer) || !/^\d*$/.test(fraction)) return null;
  return fraction ? `${sign}${integer}.${fraction}` : `${sign}${integer}`;
}
