/**
 * The Builder's draft preview (E08-009): device widths, and the links that keep a previewed
 * page inside the preview.
 */

import type { Definition } from "./definition";

export const VIEWPORTS = {
  desktop: { label: "Desktop", width: 1280, height: 800 },
  tablet: { label: "Tablet", width: 768, height: 1024 },
  mobile: { label: "Mobile", width: 375, height: 740 },
} as const;

export type Viewport = keyof typeof VIEWPORTS;
export const VIEWPORT_NAMES = Object.keys(VIEWPORTS) as Viewport[];

export function parseViewport(text: string | null | undefined): Viewport {
  return VIEWPORT_NAMES.find((v) => v === text) ?? "desktop";
}

/** The framed preview of a page of the draft. */
export function previewHref(slug: string, pageId: string): string {
  return `/preview/${encodeURIComponent(slug)}/${encodeURIComponent(pageId)}`;
}

/**
 * Where a link to a page path goes in the preview: the preview of the draft page with that
 * path, or nowhere (`#`) when the draft has no such page.
 */
export function previewLinks(slug: string, definition: Definition): (path: string) => string {
  const byPath = new Map(definition.pages.map((p) => [p.path, p.id]));
  return (path) => {
    const id = byPath.get(path);
    return id ? previewHref(slug, id) : "#";
  };
}
