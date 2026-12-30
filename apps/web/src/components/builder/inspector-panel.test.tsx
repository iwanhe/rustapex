import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { Definition } from "@/lib/builder/definition";
import { inspectorFields, inspectorTabs, type InspectorTab } from "@/lib/builder/inspector";
import { IDLE, type ActionState } from "@/lib/builder/state";
import type { Page } from "@/lib/metadata.generated";

import { InspectorPanel, type InspectorData } from "./inspector-panel";

afterEach(cleanup);

const page: Page = {
  id: "request_form",
  page_number: 10,
  name: "Purchase Request",
  path: "/requests/edit",
  regions: [
    {
      id: "header",
      type: "form",
      title: "Request header",
      source: { datasource: "primary", table: "purchase_request" },
      items: [{ name: "amount", type: "number", label: "Amount", required: true }],
    },
  ],
};
const definition: Definition = {
  schema_version: "1.1",
  application: { id: "demo", name: "Demo", slug: "demo", version: "1.0.0" },
  datasources: { primary: { type: "postgres", connection_secret: "RUSTAPEX_DB_PRIMARY" } },
  pages: [page],
};

function data(tab: InspectorTab = "general"): InspectorData {
  const fields = inspectorFields(definition, page, { kind: "item", id: "amount" });
  return {
    ref: "item:amount",
    label: "Amount",
    detail: "P10_AMOUNT · Number",
    fields,
    tabs: inspectorTabs(fields),
    tab,
    pointer: "/pages/0/regions/0/items/0",
  };
}

function panel(props: { tab?: InspectorTab; canWrite?: boolean; state?: ActionState; none?: boolean } = {}) {
  return render(
    <InspectorPanel
      data={props.none ? undefined : data(props.tab)}
      canWrite={props.canWrite ?? true}
      tabHref={(tab) => `/designer?sel=item:amount&tab=${tab}`}
      state={props.state ?? IDLE}
      pending={false}
      action={() => {}}
      hidden={(op, ref) => (
        <>
          <input type="hidden" name="op" value={op} />
          <input type="hidden" name="ref" value={ref} />
        </>
      )}
    />,
  );
}

describe("InspectorPanel (E08-007)", () => {
  it("asks for a selection when nothing is selected", () => {
    panel({ none: true });
    expect(screen.getByText(/Select a component/)).toBeTruthy();
  });

  it("shows the selected tab's fields in one form, the name editable (#130)", () => {
    panel();
    const form = screen.getByRole("form", { name: "General properties of Amount" });
    expect((within(form).getByRole("textbox", { name: "Label" }) as HTMLInputElement).value).toBe("Amount");
    expect((within(form).getByRole("textbox", { name: /^Name/ }) as HTMLInputElement).value).toBe("amount");
    expect((within(form).getByRole("combobox", { name: /Type/ }) as HTMLSelectElement).value).toBe("number");
    expect(within(form).getByRole("button", { name: "Save general" })).toBeTruthy();
    const hidden = Object.fromEntries(
      [...form.querySelectorAll<HTMLInputElement>("input[type=hidden]")].map((i) => [i.name, i.value]),
    );
    expect(hidden).toEqual({ op: "set_properties", ref: "item:amount", tab: "general" });
  });

  it("links every tab that has fields, the current one marked", () => {
    panel({ tab: "behavior" });
    const nav = screen.getByRole("navigation", { name: "Property groups" });
    const links = within(nav).getAllByRole("link");
    expect(links.map((l) => l.textContent)).toEqual(["General", "Appearance", "Source", "Behavior", "Security"]);
    expect(within(nav).getByRole("link", { name: "Behavior" }).getAttribute("aria-current")).toBe("page");
    expect(within(nav).getByRole("link", { name: "Source" }).getAttribute("href")).toBe("/designer?sel=item:amount&tab=source");
    expect((screen.getByRole("checkbox", { name: /Required/ }) as HTMLInputElement).checked).toBe(true);
  });

  it("shows refused values and the message next to their field", () => {
    panel({
      state: {
        status: "error",
        message: "Label is at most 200 characters.",
        issues: [
          { kind: "inspector", path: "label", message: "Label is at most 200 characters." },
          { kind: "schema", path: "/pages/0/regions/0/items/0/help_text", message: "Too long." },
        ],
        values: { op: "set_properties", "f.label": "too long", "f.type": "number" },
      },
    });
    const label = screen.getByRole("textbox", { name: "Label" }) as HTMLInputElement;
    expect(label.value).toBe("too long");
    expect(label.getAttribute("aria-invalid")).toBe("true");
    expect(document.getElementById(label.getAttribute("aria-describedby")!.split(" ").pop()!)!.textContent).toBe(
      "Label is at most 200 characters.",
    );
    expect(screen.getByText("Too long.")).toBeTruthy();
  });

  it("shows a refused select's value after an edit, not the one it was first drawn with (#131)", () => {
    const props = (state: ActionState) => ({
      data: data(),
      canWrite: true,
      tabHref: (tab: InspectorTab) => `/designer?sel=item:amount&tab=${tab}`,
      pending: false,
      action: () => {},
      hidden: () => null,
      state,
    });
    const { rerender } = render(<InspectorPanel {...props(IDLE)} />);
    const type = () => (screen.getByRole("combobox", { name: /Type/ }) as HTMLSelectElement).value;
    expect(type()).toBe("number");
    rerender(
      <InspectorPanel
        {...props({
          status: "error",
          message: "Refused.",
          issues: [{ kind: "inspector", path: "label", message: "Refused." }],
          values: { op: "set_properties", "f.label": "", "f.type": "text" },
        })}
      />,
    );
    expect(type()).toBe("text");
  });

  it("lets a reader look without editing", () => {
    panel({ canWrite: false });
    expect((screen.getByRole("textbox", { name: "Label" }) as HTMLInputElement).disabled).toBe(true);
    expect(screen.queryByRole("button", { name: /Save/ })).toBeNull();
  });
});

describe("inline checks", () => {
  it("mark required fields and patterns the browser can read", () => {
    panel({ tab: "source" });
    const source = screen.getByRole("textbox", { name: "Source" }) as HTMLInputElement;
    expect(source.getAttribute("pattern")).toBe("[a-z_][a-z0-9_]*");
    expect(source.required).toBe(false);
    cleanup();
    panel({ tab: "appearance" });
    // `[A-Za-z0-9_ -]` is not valid with the `v` flag: left to the server.
    expect(screen.getByRole("textbox", { name: "CSS classes" }).getAttribute("pattern")).toBeNull();
  });
});
