import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Page, Region } from "@/lib/metadata.generated";
import type { ItemValues, SubmitOutcome } from "@/lib/types";

import { EditableForm, type FormBinding } from "./form-region";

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

function binding(submit: FormBinding["submit"], items: ItemValues = {}): FormBinding {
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
    locale: "id-ID",
    submit,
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
});
