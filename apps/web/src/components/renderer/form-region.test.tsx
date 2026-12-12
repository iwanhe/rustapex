import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Page, Region } from "@/lib/metadata.generated";
import type { ItemValues, LovSearchOutcome, SubmitOutcome } from "@/lib/types";

import { EditableForm, type FormBinding } from "./form-region";
import { ActionRegion, PageActions } from "./page-actions";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  usePathname: () => "/apps/demo/expenses/edit",
}));

afterEach(cleanup);
beforeEach(() => {
  router.push.mockReset();
  router.replace.mockReset();
  router.refresh.mockReset();
});

const region: Region = {
  id: "expense_form",
  type: "form",
  title: "Expense",
  source: { datasource: "primary", table: "expenses", primary_key: "id" },
  items: [
    { name: "description", type: "text", source: "description", required: true },
    { name: "amount", type: "number", source: "amount", format_mask: "FM999G999D00" },
    { name: "approval_level", type: "hidden", source: "approval_level" },
    { name: "status", type: "display_only", source: "status" },
    { name: "notes", type: "textarea", source: "notes", read_only: true },
  ],
  buttons: [
    { name: "SAVE", label: "Save", action: "save", style: "primary" },
    { name: "CANCEL", label: "Cancel", action: "cancel" },
    { name: "BACK", label: "Back", action: "navigate", target_page: "home" },
  ],
};

const page: Page = { id: "edit", page_number: 20, name: "Edit expense", path: "/expenses/edit", regions: [region] };

function binding(
  submit: FormBinding["submit"],
  items: ItemValues = {},
  extra: Partial<FormBinding> = {},
): FormBinding {
  return {
    regionId: "expense_form",
    instance: "test",
    key: null,
    items: {
      P20_DESCRIPTION: "",
      P20_AMOUNT: "1.234,50",
      P20_APPROVAL_LEVEL: "1",
      P20_STATUS: "Draft",
      P20_NOTES: "kept",
      ...items,
    },
    rules: [
      { id: "description_required", item: "P20_DESCRIPTION", type: "required", message: "Description wajib diisi." },
      {
        id: "amount_range",
        item: "P20_AMOUNT",
        type: "range",
        min: "1",
        max: "100000",
        message: "Amount harus antara 1 dan 100000.",
      },
    ],
    lovs: {},
    locale: "id-ID",
    submit,
    searchLov: vi.fn(),
    ...extra,
  };
}

function renderForm(b: FormBinding) {
  return render(
    <EditableForm region={region} page={page} appSlug="demo" pagePaths={{ home: "/", edit: "/expenses/edit" }} binding={b} />,
  );
}

describe("EditableForm", () => {
  it("shows bound values, hides hidden items and keeps read-only ones read-only", () => {
    renderForm(binding(vi.fn()));
    expect((screen.getByLabelText(/^Amount/) as HTMLInputElement).value).toBe("1.234,50");
    expect(document.querySelector('[name="P20_APPROVAL_LEVEL"]')).toBeNull();
    expect((screen.getByLabelText(/^Notes/) as HTMLTextAreaElement).readOnly).toBe(true);
    expect(screen.getByText("Draft")).toBeDefined();
    expect(screen.getByRole("link", { name: "Back" }).getAttribute("href")).toBe("/apps/demo");
  });

  it("blocks the submit on client-side validation errors and sends nothing", () => {
    const submit = vi.fn();
    renderForm(binding(submit, { P20_AMOUNT: "500.000,00" }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(submit).not.toHaveBeenCalled();
    expect(screen.getByText("Description wajib diisi.")).toBeDefined();
    expect(screen.getByText("Amount harus antara 1 dan 100000.")).toBeDefined();
    expect(screen.getByLabelText(/^Description/).getAttribute("aria-invalid")).toBe("true");
  });

  it("sends only the items the user may change", async () => {
    const submit = vi.fn<FormBinding["submit"]>().mockResolvedValue({
      ok: true,
      operation: "create",
      key: "42",
      items: { P20_DESCRIPTION: "Taxi", P20_AMOUNT: "1.234,50", P20_STATUS: "Draft", P20_NOTES: "kept" },
      redirect: null,
    } satisfies SubmitOutcome);
    renderForm(binding(submit));
    fireEvent.change(screen.getByLabelText(/^Description/), { target: { value: "Taxi" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
    });
    expect(submit).toHaveBeenCalledWith("demo", "/expenses/edit", "SAVE", {
      P20_DESCRIPTION: "Taxi",
      P20_AMOUNT: "1.234,50",
    });
    // (`<output>` of the display-only item also has the role "status".)
    expect(screen.getByText("Saved.").closest("[role=status]")).not.toBeNull();
    expect(window.location.search).toBe("?key=42");
  });

  it("shows the server's item errors next to the items", async () => {
    const submit = vi.fn<FormBinding["submit"]>().mockResolvedValue({
      ok: false,
      message: "Some items are not valid.",
      errors: [
        { item: "P20_DESCRIPTION", validation: "description_pattern", message: "Format Description tidak sesuai." },
        { item: "P20_APPROVAL_LEVEL", validation: "level", message: "Approval level is required." },
      ],
    } satisfies SubmitOutcome);
    renderForm(binding(submit, { P20_DESCRIPTION: "x" }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
    });
    expect(screen.getByText("Format Description tidak sesuai.")).toBeDefined();
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("Some items are not valid.");
    expect(alert.textContent).toContain("Approval level is required.");
  });

  it("cancel skips validation and starts a new record", async () => {
    const submit = vi.fn<FormBinding["submit"]>().mockResolvedValue({
      ok: true,
      operation: "cancel",
      key: null,
      items: null,
      redirect: null,
    } satisfies SubmitOutcome);
    renderForm(binding(submit));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    });
    expect(submit).toHaveBeenCalledWith("demo", "/expenses/edit", "CANCEL", {});
    expect(router.replace.mock.calls.length + router.refresh.mock.calls.length).toBe(1);
  });

  it("marks required items for assistive technology", () => {
    renderForm(binding(vi.fn()));
    expect(screen.getByLabelText(/^Description/).getAttribute("aria-required")).toBe("true");
    expect(screen.getByLabelText(/^Amount/).getAttribute("aria-required")).toBeNull();
  });
});

describe("EditableForm with lists and delete", () => {
  const orderRegion: Region = {
    id: "order_form",
    type: "form",
    source: { datasource: "primary", table: "orders", primary_key: "id" },
    items: [
      {
        name: "department",
        type: "lov",
        label: "Department",
        source: "department_id",
        required: true,
        lov: { datasource: "primary", table: "departments", value_column: "id", label_column: "name" },
      },
      { name: "channel", type: "select", source: "channel", lov: { static: [{ value: "WEB", label: "Web" }] } },
    ],
    buttons: [
      { name: "SAVE", action: "save" },
      { name: "DELETE", label: "Delete", action: "delete" },
    ],
  };
  const orderPage: Page = { id: "order", page_number: 2, name: "Order", path: "/edit", regions: [orderRegion] };
  const lovs = {
    P2_DEPARTMENT: {
      entries: [
        { value: 1, label: "Finance" },
        { value: 2, label: "Sales" },
        { value: 140, label: "Warehouse" },
      ],
      has_more: true,
    },
  };
  const renderOrder = (b: FormBinding) =>
    render(<EditableForm region={orderRegion} page={orderPage} appSlug="shop" pagePaths={{}} binding={b} />);
  const orderBinding = (extra: Partial<FormBinding>) =>
    binding(vi.fn(), {}, { regionId: "order_form", items: { P2_DEPARTMENT: 140, P2_CHANNEL: "WEB" }, lovs, ...extra });

  it("fills a select from the table list and keeps the current value's label", () => {
    renderOrder(orderBinding({}));
    const select = screen.getByLabelText(/^Department/) as HTMLSelectElement;
    expect(select.value).toBe("140");
    expect(Array.from(select.options).map((o) => o.text)).toEqual(["—", "Finance", "Sales", "Warehouse"]);
    expect((screen.getByLabelText(/^Channel/) as HTMLSelectElement).value).toBe("WEB");
    // Only long table lists get a search box.
    expect(screen.getAllByRole("searchbox")).toHaveLength(1);
  });

  it("searches a long list on the server and keeps the selected entry", async () => {
    const searchLov = vi.fn<FormBinding["searchLov"]>().mockResolvedValue({
      ok: true,
      lov: { entries: [{ value: 2, label: "Sales" }], has_more: false },
    } satisfies LovSearchOutcome);
    renderOrder(orderBinding({ searchLov }));
    fireEvent.change(screen.getByRole("searchbox", { name: "Search Department" }), { target: { value: "sal" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Search" }));
    });
    expect(searchLov).toHaveBeenCalledWith("shop", "/edit", "P2_DEPARTMENT", "sal", {});
    const select = screen.getByLabelText(/^Department/) as HTMLSelectElement;
    expect(Array.from(select.options).map((o) => o.text)).toEqual(["—", "Warehouse", "Sales"]);
    expect(select.value).toBe("140");
    expect(screen.getByText("1 matches.")).toBeDefined();
  });

  it("shows a failed search without changing the list", async () => {
    const searchLov = vi.fn<FormBinding["searchLov"]>().mockResolvedValue({ ok: false, message: "Search is too long." });
    renderOrder(orderBinding({ searchLov }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Search" }));
    });
    expect(screen.getByText("Search is too long.")).toBeDefined();
    expect((screen.getByLabelText(/^Department/) as HTMLSelectElement).options).toHaveLength(4);
  });

  it("offers delete only for an existing record, after a confirmation", async () => {
    renderOrder(orderBinding({}));
    expect(screen.queryByRole("button", { name: "Delete" })).toBeNull();
    cleanup();

    const submit = vi.fn<FormBinding["submit"]>().mockResolvedValue({
      ok: true,
      operation: "delete",
      key: null,
      items: null,
      redirect: "/",
    } satisfies SubmitOutcome);
    const confirm = vi.spyOn(window, "confirm").mockReturnValueOnce(false).mockReturnValueOnce(true);
    renderOrder(orderBinding({ key: "7", submit }));
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect(submit).not.toHaveBeenCalled();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    });
    expect(submit).toHaveBeenCalledWith("shop", "/edit", "DELETE", {});
    expect(router.push).toHaveBeenCalledWith("/apps/shop");
    confirm.mockRestore();
  });
});

describe("EditableForm as a filter form with cascading lists (#122, #123)", () => {
  const filters: Region = {
    id: "filters",
    type: "region",
    items: [
      {
        name: "department",
        type: "select",
        lov: { datasource: "primary", query: { type: "sql", dialect: "postgres", statement: "select name, code from d" } },
      },
      {
        name: "cost_center",
        type: "select",
        lov: {
          datasource: "primary",
          table: "cost_centers",
          value_column: "code",
          label_column: "name",
          parents: [{ item: "department", column: "department" }],
        },
      },
      {
        name: "project",
        type: "select",
        lov: {
          datasource: "primary",
          table: "projects",
          value_column: "code",
          label_column: "name",
          parents: [{ item: "cost_center", column: "cost_center" }],
        },
      },
    ],
    buttons: [{ name: "GO", label: "Go", action: "submit" }],
  };
  const desk: Page = { id: "desk", page_number: 10, name: "Desk", path: "/", regions: [filters] };
  const list = (...labels: string[]) => ({
    entries: labels.map((label) => ({ value: label.slice(0, 3).toUpperCase(), label })),
    has_more: false,
  });
  const deskBinding = (extra: Partial<FormBinding>): FormBinding =>
    binding(vi.fn(), {}, {
      regionId: "filters",
      items: { P10_DEPARTMENT: "FIN", P10_COST_CENTER: "LED", P10_PROJECT: "AUD" },
      lovs: { P10_DEPARTMENT: list("Finance", "Information"), P10_COST_CENTER: list("Ledger"), P10_PROJECT: list("Audit") },
      lovParents: { P10_COST_CENTER: ["P10_DEPARTMENT"], P10_PROJECT: ["P10_COST_CENTER"] },
      filter: true,
      rules: [],
      ...extra,
    });
  const options = (label: RegExp) =>
    Array.from((screen.getByLabelText(label) as HTMLSelectElement).options).map((o) => o.text);

  it("clears and reloads every list below a changed parent, with the new parent values", async () => {
    const searchLov = vi.fn<FormBinding["searchLov"]>(async (_slug, _path, item) => ({
      ok: true,
      lov: item === "P10_COST_CENTER" ? list("Servers") : list(),
    }));
    render(<EditableForm region={filters} page={desk} appSlug="desk" pagePaths={{}} binding={deskBinding({ searchLov })} />);
    expect(options(/^Cost center/)).toEqual(["—", "Ledger"]);

    await act(async () => {
      fireEvent.change(screen.getByLabelText(/^Department/), { target: { value: "INF" } });
    });
    expect(searchLov).toHaveBeenCalledWith("desk", "/", "P10_COST_CENTER", "", { P10_DEPARTMENT: "INF" });
    expect(searchLov).toHaveBeenCalledWith("desk", "/", "P10_PROJECT", "", { P10_COST_CENTER: "" });
    expect(options(/^Cost center/)).toEqual(["—", "Servers"]);
    expect((screen.getByLabelText(/^Cost center/) as HTMLSelectElement).value).toBe("");
    expect(options(/^Project/)).toEqual(["—"]);
    expect((screen.getByLabelText(/^Project/) as HTMLSelectElement).value).toBe("");
  });

  it("keeps the children when the parent keeps its value", async () => {
    const searchLov = vi.fn<FormBinding["searchLov"]>();
    render(<EditableForm region={filters} page={desk} appSlug="desk" pagePaths={{}} binding={deskBinding({ searchLov })} />);
    await act(async () => {
      fireEvent.change(screen.getByLabelText(/^Project/), { target: { value: "" } });
    });
    expect(searchLov).not.toHaveBeenCalled();
    expect((screen.getByLabelText(/^Cost center/) as HTMLSelectElement).value).toBe("LED");
  });

  it("reloads the page after a submit so its reports read the new values", async () => {
    const submit = vi.fn<FormBinding["submit"]>().mockResolvedValue({
      ok: true,
      operation: "none",
      key: null,
      items: { P10_DEPARTMENT: "FIN", P10_COST_CENTER: "LED", P10_PROJECT: "AUD" },
      redirect: null,
    } satisfies SubmitOutcome);
    window.history.replaceState(null, "", "/apps/desk");
    render(<EditableForm region={filters} page={desk} appSlug="desk" pagePaths={{}} binding={deskBinding({ submit })} />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Go" }));
    });
    expect(submit).toHaveBeenCalledWith("desk", "/", "GO", {
      P10_DEPARTMENT: "FIN",
      P10_COST_CENTER: "LED",
      P10_PROJECT: "AUD",
    });
    expect(router.refresh).toHaveBeenCalled();
    expect(screen.queryByText("Saved.")).toBeNull();

    // From a later page of rows, back to the first one.
    window.history.replaceState(null, "", "/apps/desk?requests_page=3");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Go" }));
    });
    expect(router.replace).toHaveBeenCalledWith("/apps/demo/expenses/edit");
    window.history.replaceState(null, "", "/");
  });
});

describe("EditableForm with dynamic actions (E04-006)", () => {
  const actionRegion: Region = {
    ...region,
    items: [
      { name: "description", type: "text", source: "description" },
      { name: "amount", type: "number", source: "amount", format_mask: "FM999G999G999D00" },
      { name: "finance_approval", type: "checkbox", label: "Finance approval", source: "finance_approval", hidden: true },
      { name: "approval_level", type: "hidden", source: "approval_level" },
      { name: "cost_center", type: "text", source: "cost_center" },
    ],
  };
  const actionPage: Page = {
    ...page,
    regions: [actionRegion, { id: "finance_note", type: "region", text: "Finance reviews this request." }],
    actions: [
      {
        id: "finance_threshold",
        event: "change",
        target: "amount",
        condition: { operator: "greater_than", value: 10000000 },
        execute: [
          { type: "show", target: "finance_approval" },
          { type: "show", target: "finance_note" },
          { type: "set_value", target: "approval_level", value: "FINANCE" },
          { type: "disable", target: "cost_center" },
          { type: "alert", value: "This request needs finance approval." },
        ],
      },
      { id: "save_on_click", event: "click", target: "description", execute: [{ type: "submit", value: "SAVE" }] },
    ],
  };

  function renderPage(b: FormBinding) {
    const paths = { home: "/", edit: "/expenses/edit" };
    return render(
      <PageActions page={actionPage} appSlug="demo" pagePaths={paths} initial={{ amount: "1000" }}>
        <EditableForm region={actionRegion} page={actionPage} appSlug="demo" pagePaths={paths} binding={b} />
        <ActionRegion id="finance_note" clickable={false}>
          <p>Finance reviews this request.</p>
        </ActionRegion>
      </PageActions>,
    );
  }

  const start = (submit: FormBinding["submit"]) =>
    binding(submit, { P20_AMOUNT: "1.000,00", P20_FINANCE_APPROVAL: null, P20_APPROVAL_LEVEL: "STANDARD", P20_COST_CENTER: "CC1" }, { rules: [] });

  it("shows, sets and disables while the condition holds, and says so", () => {
    renderPage(start(vi.fn()));
    expect(screen.queryByLabelText("Finance approval")).toBeNull();
    expect(screen.queryByText("Finance reviews this request.")).toBeNull();
    expect((screen.getByLabelText(/^Cost center/) as HTMLInputElement).readOnly).toBe(false);

    fireEvent.change(screen.getByLabelText(/^Amount/), { target: { value: "15.000.000,00" } });
    expect(screen.getByLabelText("Finance approval")).toBeDefined();
    expect(screen.getByText("Finance reviews this request.")).toBeDefined();
    expect((screen.getByLabelText(/^Cost center/) as HTMLInputElement).readOnly).toBe(true);
    expect(screen.getByRole("alert").textContent).toContain("This request needs finance approval.");

    fireEvent.change(screen.getByLabelText(/^Amount/), { target: { value: "2.000,00" } });
    expect(screen.queryByLabelText("Finance approval")).toBeNull();
    expect(screen.queryByText("Finance reviews this request.")).toBeNull();
  });

  it("sends the revealed item and never the held or disabled ones", async () => {
    const submit = vi.fn<FormBinding["submit"]>().mockResolvedValue({ ok: true, operation: "create", key: "7", items: null, redirect: null });
    renderPage(start(submit));
    fireEvent.change(screen.getByLabelText(/^Amount/), { target: { value: "15.000.000,00" } });
    fireEvent.click(screen.getByLabelText("Finance approval"));
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save" })));
    expect(submit).toHaveBeenCalledWith("demo", "/expenses/edit", "SAVE", {
      P20_DESCRIPTION: "",
      P20_AMOUNT: "15.000.000,00",
      P20_FINANCE_APPROVAL: true,
    });
  });

  it("below the threshold sends the cost center and not the hidden checkbox", async () => {
    const submit = vi.fn<FormBinding["submit"]>().mockResolvedValue({ ok: true, operation: "create", key: "7", items: null, redirect: null });
    renderPage(start(submit));
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Save" })));
    expect(submit).toHaveBeenCalledWith("demo", "/expenses/edit", "SAVE", {
      P20_DESCRIPTION: "",
      P20_AMOUNT: "1.000,00",
      P20_COST_CENTER: "CC1",
    });
  });

  it("a click action can submit the page", async () => {
    const submit = vi.fn<FormBinding["submit"]>().mockResolvedValue({ ok: true, operation: "create", key: "7", items: null, redirect: null });
    renderPage(start(submit));
    await act(async () => fireEvent.click(screen.getByLabelText(/^Description/)));
    expect(submit).toHaveBeenCalledWith("demo", "/expenses/edit", "SAVE", expect.objectContaining({ P20_AMOUNT: "1.000,00" }));
  });
});
