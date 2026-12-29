import { describe, expect, it } from "vitest";

import type { Definition } from "./definition";
import { diffDefinitions, diffLines, hunks, summarize } from "./diff";

/** The Purchase Request demo (examples/purchase-request/app.yaml) as JSON. */
const DEMO = {
  schema_version: "1.0",
  application: {
    id: "app_purchase_request",
    name: "Purchase Request",
    slug: "purchase-request",
    version: "1.1.0",
    home_page: "request_list",
    settings: {
      theme: "default",
      timezone: "Asia/Jakarta",
      locale: "id-ID",
    },
    security: {
      authentication: true,
      roles: ["APP_USER", "APPROVER", "FINANCE"],
    },
    navigation: {
      type: "side_menu",
      items: [
        {
          label: "Requests",
          page: "request_list",
        },
        {
          label: "New Request",
          page: "request_form",
        },
      ],
    },
  },
  datasources: {
    primary: {
      type: "postgres",
      connection_secret: "RUSTAPEX_DB_PRIMARY",
    },
  },
  pages: [
    {
      id: "request_list",
      page_number: 1,
      name: "Purchase Requests",
      path: "/requests",
      type: "report",
      authorization: {
        roles: ["APP_USER", "APPROVER", "FINANCE"],
      },
      regions: [
        {
          id: "request_report",
          type: "interactive_report",
          title: "Purchase Requests",
          source: {
            datasource: "primary",
            table: "purchase_requests",
            primary_key: "id",
            columns: ["request_number", "request_date", "department", "description", "amount", "status"],
            order_by: [
              {
                column: "request_date",
                direction: "desc",
              },
              {
                column: "request_number",
                direction: "desc",
              },
            ],
            page_size: 25,
          },
          row_link: {
            page: "request_form",
            label: "Open",
          },
          buttons: [
            {
              name: "CREATE",
              label: "New Request",
              action: "navigate",
              target_page: "request_form",
              style: "primary",
              authorization: {
                roles: ["APP_USER"],
              },
            },
          ],
        },
      ],
    },
    {
      id: "request_form",
      page_number: 10,
      name: "Purchase Request",
      path: "/requests/edit",
      type: "form",
      layout: {
        type: "two_column",
      },
      authorization: {
        roles: ["APP_USER"],
      },
      regions: [
        {
          id: "request_header",
          type: "form",
          title: "Request Header",
          source: {
            datasource: "primary",
            table: "purchase_requests",
            primary_key: "id",
          },
          items: [
            {
              name: "request_number",
              type: "display_only",
              label: "Request Number",
              source: "request_number",
              read_only: true,
            },
            {
              name: "request_date",
              type: "date",
              label: "Request Date",
              source: "request_date",
              required: true,
            },
            {
              name: "department",
              type: "lov",
              label: "Department",
              source: "department",
              required: true,
              lov: {
                datasource: "primary",
                table: "departments",
                value_column: "code",
                label_column: "name",
              },
            },
            {
              name: "description",
              type: "text",
              label: "Description",
              source: "description",
              required: true,
            },
            {
              name: "amount",
              type: "number",
              label: "Amount (IDR)",
              source: "amount",
              required: true,
              format_mask: "999G999G999G990",
            },
            {
              name: "status",
              type: "display_only",
              label: "Status",
              source: "status",
              read_only: true,
            },
          ],
          buttons: [
            {
              name: "SAVE",
              label: "Save",
              action: "save",
              style: "primary",
              target_page: "request_list",
            },
            {
              name: "DELETE",
              label: "Delete",
              action: "delete",
              style: "danger",
              target_page: "request_list",
              authorization: {
                roles: ["APP_USER"],
              },
            },
            {
              name: "CANCEL",
              action: "navigate",
              target_page: "request_list",
            },
          ],
        },
      ],
      validations: [
        {
          id: "amount_positive",
          type: "greater_than",
          item: "amount",
          value: 0,
          message: "Amount must be greater than zero.",
        },
        {
          id: "description_length",
          type: "max_length",
          item: "description",
          value: 200,
          message: "Description must be at most 200 characters.",
        },
      ],
    },
  ],
};

const demo = (): Definition => structuredClone(DEMO) as unknown as Definition;

const form = (d: Definition) => d.pages.find((p) => p.id === "request_form")!;
const header = (d: Definition) => form(d).regions![0];

describe("diffDefinitions (E08-013)", () => {
  it("finds nothing between a document and a copy of it with keys in another order", () => {
    const a = demo();
    const reverse = (v: unknown): unknown =>
      Array.isArray(v)
        ? v.map(reverse)
        : v !== null && typeof v === "object"
          ? Object.fromEntries(
              Object.entries(v)
                .reverse()
                .map(([k, x]) => [k, reverse(x)]),
            )
          : v;
    const b = reverse(a) as Definition;
    expect(JSON.stringify(b)).not.toBe(JSON.stringify(a));
    expect(diffDefinitions(a, structuredClone(a))).toEqual([]);
    expect(diffDefinitions(a, b)).toEqual([]);
  });

  it("lists added, changed and removed pages, regions and items (AC: r1 vs r2)", () => {
    const r1 = demo();
    const r2 = structuredClone(r1);
    // Added page with a region and an item.
    r2.pages.push({
      id: "about",
      page_number: 99,
      name: "About",
      path: "/about",
      regions: [
        {
          id: "about_text",
          type: "region",
          title: "About",
          items: [{ name: "note", type: "display_only", label: "Note" }],
        },
      ],
    } as Definition["pages"][number]);
    // Changed item and region.
    header(r2).items![3].label = "What is needed";
    header(r2).title = "Header";
    // Removed item and the validation that used it.
    header(r2).items = header(r2).items!.filter((i) => i.name !== "amount");
    form(r2).validations = form(r2).validations!.filter((v) => v.item !== "amount");
    // Removed page.
    r2.pages = r2.pages.filter((p) => p.id !== "request_list") as Definition["pages"];

    const changes = diffDefinitions(r1, r2);
    const line = (c: (typeof changes)[number]) =>
      `${c.kind} ${c.object} ${c.id}${c.fields.length ? ` [${c.fields.join(",")}]` : ""}`;
    expect(changes.map(line)).toEqual([
      "changed region request_header [title]",
      "changed item description [label]",
      "added page about",
      "added region about_text",
      "added item note",
      "removed page request_list",
      "removed region request_report",
      "removed button CREATE",
      "removed item amount",
      "removed validation amount_positive",
    ]);
    expect(changes.find((c) => c.id === "description")!.where).toBe("page request_form, region request_header");
    expect(summarize(changes)).toEqual({ added: 3, changed: 2, removed: 5 });
  });

  it("reports a component moved to another region as moved, not as removed and added", () => {
    const r1 = demo();
    const r2 = structuredClone(r1);
    const page = form(r2);
    const item = header(r2).items!.splice(0, 1)[0];
    page.regions!.push({
      id: "extra",
      type: "region",
      title: "Extra",
      items: [item],
    } as never);
    const moved = diffDefinitions(r1, r2).find((c) => c.id === "request_number");
    expect(moved).toEqual({
      kind: "changed",
      object: "item",
      id: "request_number",
      where: "page request_form, region extra",
      fields: ["moved"],
    });
  });

  it("reports a reorder among siblings as a position change", () => {
    const r1 = demo();
    const r2 = structuredClone(r1);
    const items = header(r2).items!;
    [items[0], items[1]] = [items[1], items[0]];
    expect(diffDefinitions(r1, r2).map((c) => `${c.id} ${c.fields.join(",")}`)).toEqual([
      "request_date position",
      "request_number position",
    ]);
  });

  it("sees application settings, menu and datasource changes", () => {
    const r1 = demo();
    const r2 = structuredClone(r1);
    r2.application.name = "Purchasing";
    r2.application.navigation!.items!.pop();
    r2.datasources!.reporting = {
      type: "postgres",
      connection_secret: "RUSTAPEX_DB_REPORTING",
    } as never;
    expect(diffDefinitions(r1, r2).map((c) => `${c.kind} ${c.object} ${c.fields.join(",")}`)).toEqual([
      "changed application name",
      "changed navigation items",
      "added datasource ",
    ]);
  });
});

describe("diffLines", () => {
  const apply = (ops: ReturnType<typeof diffLines>) => ({
    old: ops.filter((o) => o.op !== "add").map((o) => o.text),
    new: ops.filter((o) => o.op !== "remove").map((o) => o.text),
  });

  it("keeps equal texts and marks additions and removals", () => {
    expect(diffLines("a\nb\n", "a\nb\n").every((o) => o.op === "same")).toBe(true);
    expect(diffLines("", "")).toEqual([]);
    expect(diffLines("a\nb\nc", "a\nx\nc")).toEqual([
      { op: "same", text: "a", oldLine: 1, newLine: 1 },
      { op: "remove", text: "b", oldLine: 2 },
      { op: "add", text: "x", newLine: 2 },
      { op: "same", text: "c", oldLine: 3, newLine: 3 },
    ]);
    expect(diffLines("", "a\nb").map((o) => o.op)).toEqual(["add", "add"]);
    expect(diffLines("a\nb", "").map((o) => o.op)).toEqual(["remove", "remove"]);
  });

  it("rebuilds both texts and finds a shortest edit for random inputs", () => {
    let seed = 7;
    const rand = () => (seed = (seed * 1103515245 + 12345) % 2 ** 31) / 2 ** 31;
    const lcs = (a: string[], b: string[]) => {
      const t = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
      for (let i = 1; i <= a.length; i++)
        for (let j = 1; j <= b.length; j++)
          t[i][j] = a[i - 1] === b[j - 1] ? t[i - 1][j - 1] + 1 : Math.max(t[i - 1][j], t[i][j - 1]);
      return t[a.length][b.length];
    };
    for (let round = 0; round < 300; round++) {
      const make = () => Array.from({ length: Math.floor(rand() * 12) }, () => "abcd"[Math.floor(rand() * 4)]);
      const a = make();
      const b = make();
      const ops = diffLines(a.join("\n"), b.join("\n"));
      expect(apply(ops)).toEqual({ old: a, new: b });
      expect(ops.filter((o) => o.op === "same").length).toBe(lcs(a, b));
    }
  });

  it("lists added, changed and removed row policies", () => {
    const base = DEMO as unknown as Definition;
    const policy = (role: string) => ({
      ...base,
      row_policies: [
        {
          id: "own_department",
          datasource: "primary",
          table: "purchase_requests",
          bypass_roles: [role],
          conditions: [{ column: "department", attribute: "department" }],
        },
      ],
    });
    const one = policy("APPROVER") as unknown as Definition;
    const two = policy("FINANCE") as unknown as Definition;
    const pick = (a: Definition, b: Definition) =>
      diffDefinitions(a, b).map((c) => `${c.kind} ${c.object} ${c.id} ${c.fields.join(",")}`.trim());
    expect(pick(base, one)).toEqual(["added row_policy own_department"]);
    expect(pick(one, two)).toEqual(["changed row_policy own_department bypass_roles"]);
    expect(pick(one, base)).toEqual(["removed row_policy own_department"]);
  });

  it("groups changes into hunks with context and line numbers", () => {
    const old = Array.from({ length: 20 }, (_, i) => `line ${i + 1}`);
    const next = [...old];
    next[1] = "changed 2";
    next[17] = "changed 18";
    const groups = hunks(diffLines(old.join("\n"), next.join("\n")), 2);
    expect(groups).toHaveLength(2);
    expect(groups[0].oldStart).toBe(1);
    expect(groups[1].oldStart).toBe(16);
    expect(groups[1].newStart).toBe(16);
    expect(hunks(diffLines("a", "a"))).toEqual([]);
  });
});
