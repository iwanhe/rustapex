import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { AppShell } from "@/lib/types";

vi.mock("@/app/login/actions", () => ({ signOut: vi.fn() }));

import { RuntimeChrome } from "./runtime-chrome";

afterEach(cleanup);

const app: AppShell = {
  id: "app_demo",
  name: "Demo",
  slug: "demo",
  version: "1.0.0",
  description: null,
  home_path: "/",
  navigation: null,
};

describe("RuntimeChrome themes (E12-002)", () => {
  it("keeps the built-in look without a theme", () => {
    const { container } = render(<RuntimeChrome app={app} revision={1} session={null}><p>Page</p></RuntimeChrome>);
    const root = container.querySelector("[data-app=demo]") as HTMLElement;
    expect(root.dataset.theme).toBe("default");
    expect(root.getAttribute("style")).toBeNull();
  });

  it("applies the chosen theme's tokens as custom properties", () => {
    const themed: AppShell = {
      ...app,
      theme: {
        id: "ocean",
        name: "Ocean",
        colors: {
          primary: "#0b5394",
          on_primary: "#ffffff",
          background: "#f4f8fb",
          surface: "#ffffff",
          text: "#10202f",
          muted: "#4a5a6a",
          border: "#c7d3de",
          danger: "#b3261e",
        },
      },
    };
    const { container } = render(<RuntimeChrome app={themed} revision={1} session={null}><p>Page</p></RuntimeChrome>);
    const root = container.querySelector("[data-app=demo]") as HTMLElement;
    expect(root.dataset.theme).toBe("ocean");
    expect(root.style.getPropertyValue("--app-primary")).toBe("#0b5394");
    expect(root.style.getPropertyValue("--color-slate-900")).toBe("#10202f");
  });
});
