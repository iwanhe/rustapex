import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const { generatePagesAction } = vi.hoisted(() => ({
  generatePagesAction: vi.fn(async () => ({
    status: "ok" as const,
    message: "Added a report page and a form page for purchase_requests to draft r2.",
    issues: [],
    reportPage: "purchase_requests_list",
    formPage: "purchase_requests_form",
    skipped: ["photo: no item edits type `bytea`"],
  })),
}));
vi.mock("@/app/builder/actions", () => ({ generatePagesAction }));

import { GeneratePagesForm } from "./generate-pages-form";

afterEach(() => {
  cleanup();
  generatePagesAction.mockClear();
});

const base = "a".repeat(64);
const tables = [
  { schema: "public", name: "departments", kind: "table" as const },
  { schema: "public", name: "purchase_requests", kind: "table" as const },
  { schema: "audit", name: "events", kind: "view" as const },
];

describe("CRUD page generator (E08-012)", () => {
  it("lists the datasource's tables and sends the picked one with the base checksum", async () => {
    render(
      <GeneratePagesForm
        slug="demo"
        base={base}
        datasources={["primary"]}
        selected="primary"
        tables={tables}
        tablesError={null}
        canWrite
      />,
    );
    const form = screen.getByRole("form", { name: "Generate pages" });
    const select = within(form).getByLabelText("Table") as HTMLSelectElement;
    expect(
      within(select)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["departments", "purchase_requests", "audit.events (view)"]);
    fireEvent.change(select, { target: { value: "public.purchase_requests" } });
    // Master-detail (#134): a table may be picked whose rows the form page lists; views cannot.
    const detail = within(form).getByRole("combobox", { name: /Detail table/ }) as HTMLSelectElement;
    expect(within(detail).getAllByRole("option").map((o) => o.textContent)).toEqual(["None", "departments", "purchase_requests"]);
    fireEvent.change(detail, { target: { value: "public.departments" } });
    fireEvent.click(within(form).getByRole("button", { name: "Generate pages" }));
    await waitFor(() => expect(generatePagesAction).toHaveBeenCalledTimes(1));
    const sent = (generatePagesAction.mock.calls[0] as unknown as [unknown, FormData])[1];
    expect(Object.fromEntries(sent.entries())).toEqual({
      slug: "demo",
      base,
      datasource: "primary",
      table: "public.purchase_requests",
      detail: "public.departments",
    });
    // No connection secret goes with an existing datasource.
    expect(sent.has("connection_secret")).toBe(false);

    expect(await screen.findByRole("status")).toBeTruthy();
    const links = within(screen.getByRole("region", { name: "Generated pages" })).getAllByRole("link");
    expect(links.map((l) => l.getAttribute("href"))).toEqual([
      "/builder/apps/demo/pages/purchase_requests_list",
      "/builder/apps/demo/pages/purchase_requests_form",
    ]);
    expect(screen.getByText(/Columns left out: photo/)).toBeTruthy();
  });

  it("asks for a datasource and its RUSTAPEX_DB_ secret when the application has none", () => {
    render(
      <GeneratePagesForm
        slug="demo"
        base={base}
        datasources={[]}
        selected={null}
        tables={null}
        tablesError={null}
        canWrite
      />,
    );
    const form = screen.getByRole("form", { name: "Generate pages" });
    expect((within(form).getByLabelText("Datasource name") as HTMLInputElement).value).toBe("primary");
    expect((within(form).getByLabelText("Connection secret") as HTMLInputElement).value).toBe("RUSTAPEX_DB_PRIMARY");
    // Without discovery the table is typed.
    expect(within(form).getByLabelText("Table").tagName).toBe("INPUT");
    expect(within(form).getByLabelText("Schema").tagName).toBe("INPUT");
  });

  it("falls back to a typed table name when discovery failed, and says why", () => {
    render(
      <GeneratePagesForm
        slug="demo"
        base={base}
        datasources={["primary", "reporting"]}
        selected="reporting"
        tables={null}
        tablesError="The tables of reporting could not be listed: datasource unavailable"
        canWrite
      />,
    );
    expect(screen.getByText(/could not be listed/)).toBeTruthy();
    const pick = screen.getByRole("form", { name: "Choose datasource" });
    expect(pick.getAttribute("method")).toBe("get");
    expect((within(pick).getByLabelText("Datasource") as HTMLSelectElement).value).toBe("reporting");
    const form = screen.getByRole("form", { name: "Generate pages" });
    expect(within(form).getByLabelText("Table").tagName).toBe("INPUT");
  });

  it("offers nothing to a user without apps:write", () => {
    render(
      <GeneratePagesForm
        slug="demo"
        base={base}
        datasources={["primary"]}
        selected="primary"
        tables={tables}
        tablesError={null}
        canWrite={false}
      />,
    );
    expect(screen.queryByRole("form")).toBeNull();
    expect(screen.getByText(/needs the ADMIN or DEVELOPER role/)).toBeTruthy();
  });
});
