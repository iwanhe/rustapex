import type { Item, Page } from "./metadata.generated";

/** APEX-style qualified item name: page 10, item `amount` → `P10_AMOUNT`. */
export function qualifiedName(page: Pick<Page, "page_number">, item: Pick<Item, "name">): string {
  return `P${page.page_number}_${item.name.toUpperCase()}`;
}

/** `request_number` → `Request number`. */
export function humanize(identifier: string): string {
  const text = identifier.replace(/_/g, " ").toLowerCase();
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** Runtime URL of a page path under the application slug. */
export function runtimeHref(appSlug: string, path: string): string {
  return `/apps/${encodeURIComponent(appSlug)}${path === "/" ? "" : path}`;
}
