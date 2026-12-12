import { describe, expect, it } from "vitest";

import nextConfig from "../../../next.config";
import type { Definition } from "./definition";
import { parseViewport, previewHref, previewLinks, VIEWPORTS } from "./preview";

const definition: Definition = {
  schema_version: "1.1",
  application: { id: "demo", name: "Demo", slug: "demo", version: "1.0.0" },
  pages: [
    { id: "home", page_number: 1, name: "Home", path: "/" },
    { id: "request_form", page_number: 10, name: "Request", path: "/requests/edit" },
  ],
};

describe("preview (E08-009)", () => {
  it("offers desktop, tablet and mobile widths, desktop by default", () => {
    expect(Object.values(VIEWPORTS).map((v) => v.width)).toEqual([1280, 768, 375]);
    expect(parseViewport("mobile")).toBe("mobile");
    expect(parseViewport(undefined)).toBe("desktop");
    expect(parseViewport("watch")).toBe("desktop");
  });

  it("keeps links inside the preview", () => {
    const href = previewLinks("demo", definition);
    expect(href("/")).toBe("/preview/demo/home");
    expect(href("/requests/edit")).toBe("/preview/demo/request_form");
    expect(href("/elsewhere")).toBe("#");
    expect(previewHref("my app", "p")).toBe("/preview/my%20app/p");
  });
});

describe("frame headers (E08-009)", () => {
  /** The headers a path gets: the last matching rule wins, as in Next.js. */
  async function headersFor(path: string): Promise<Record<string, string>> {
    const rules = (await nextConfig.headers?.()) ?? [];
    const out: Record<string, string> = {};
    for (const rule of rules) {
      const prefix = rule.source.replace("/:path*", "");
      if (rule.source === "/:path*" || path === prefix || path.startsWith(`${prefix}/`)) {
        for (const h of rule.headers) out[h.key] = h.value;
      }
    }
    return out;
  }

  it("lets only the Builder's own origin frame the preview", async () => {
    const preview = await headersFor("/preview/demo/home");
    expect(preview["X-Frame-Options"]).toBe("SAMEORIGIN");
    expect(preview["Content-Security-Policy"]).toBe("frame-ancestors 'self'");
    expect(preview["Cache-Control"]).toBe("private, no-store");
  });

  it("keeps every other page unframeable, the runtime and the Builder included", async () => {
    for (const path of ["/apps/demo", "/builder/apps/demo/pages/home/preview", "/login", "/previewer"]) {
      expect((await headersFor(path))["X-Frame-Options"], path).toBe("DENY");
    }
  });
});
