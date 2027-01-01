import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const { editDraftAction, setAttributeValuesAction } = vi.hoisted(() => ({
  editDraftAction: vi.fn(async () => ({ status: "ok" as const, message: "Saved.", issues: [] })),
  setAttributeValuesAction: vi.fn(async () => ({ status: "ok" as const, message: "Set.", issues: [] })),
}));
vi.mock("@/app/builder/actions", () => ({ editDraftAction, setAttributeValuesAction }));

import type { Definition } from "@/lib/builder/definition";
import { policyFromForm } from "@/lib/builder/row-policies";

import { SecurityEditor } from "./security-editor";

afterEach(() => {
  cleanup();
  sessionStorage.clear();
});

const definition: Definition = {
  schema_version: "1.9",
  application: {
    id: "app_demo",
    name: "Demo",
    slug: "demo",
    version: "1.0.0",
    security: { roles: ["APP_USER", "APPROVER"], user_attributes: ["department"] },
  },
  datasources: { primary: { type: "postgres", connection_secret: "RUSTAPEX_DB_PRIMARY" } },
  pages: [{ id: "home", page_number: 1, name: "Home", path: "/" }],
  row_policies: [
    {
      id: "change_drafts",
      datasource: "primary",
      table: "requests",
      applies_to: ["write"],
      bypass_roles: ["APPROVER"],
      conditions: [{ column: "status", values: ["DRAFT"] }],
    },
  ],
};

const attributes = {
  declared: ["department"],
  attributes: [{ username: "andi", name: "department", values: ["IT"] }],
};

function editor(canWrite = true, values: typeof attributes | null = attributes) {
  return render(
    <SecurityEditor slug="demo" base={"a".repeat(64)} definition={definition} canWrite={canWrite} attributes={values} />,
  );
}

describe("SecurityEditor (E07-015)", () => {
  it("lists policies in words, with what they limit and who they do not limit", () => {
    editor();
    const list = screen.getByRole("list", { name: "Row policies" });
    expect(within(list).getByText("change_drafts")).toBeTruthy();
    expect(within(list).getByText(/requests · Writing only/)).toBeTruthy();
    expect(within(list).getByText("status is one of DRAFT")).toBeTruthy();
    expect(within(list).getByText("Not limited for: APPROVER")).toBeTruthy();
  });

  it("opens the policy as a form whose fields read back as the stored policy", () => {
    editor();
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    const form = screen.getByRole("form", { name: "Edit policy change_drafts" }) as HTMLFormElement;
    const data = new FormData(form);
    expect(data.get("op")).toBe("save_row_policy");
    expect(data.get("original")).toBe("change_drafts");
    expect(policyFromForm(data)).toMatchObject({
      id: "change_drafts",
      read: false,
      write: true,
      bypassRoles: ["APPROVER"],
      conditions: [{ column: "status", operator: "in", source: "values", values: "DRAFT" }],
    });
  });

  it("hides the compared-with fields for a null test", () => {
    editor();
    fireEvent.click(screen.getByRole("button", { name: "Add policy" }));
    const form = screen.getByRole("form", { name: "New policy" });
    const condition = within(form).getByRole("group", { name: "Condition 1" });
    fireEvent.change(within(condition).getByLabelText("Test"), { target: { value: "is_null" } });
    expect(within(condition).queryByLabelText("Compared with")).toBeNull();
    fireEvent.click(within(form).getByRole("button", { name: "Add condition" }));
    expect(within(form).getByRole("group", { name: "Condition 2" })).toBeTruthy();
  });

  it("shows users' values and the form to set them", () => {
    editor();
    expect(screen.getByRole("cell", { name: "andi" })).toBeTruthy();
    expect(screen.getByRole("cell", { name: "IT" })).toBeTruthy();
    expect(screen.getByRole("form", { name: "Set a user's values" })).toBeTruthy();
  });

  it("offers no edits to a reader, and no values before the first publish", () => {
    editor(false, null);
    expect(screen.queryByRole("button", { name: "Add policy" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
    expect(screen.queryByRole("form", { name: "Declare an attribute" })).toBeNull();
    expect(screen.getByText(/Publish the application to give users attribute values/)).toBeTruthy();
    cleanup();
    editor(false);
    expect(screen.getByRole("cell", { name: "andi" })).toBeTruthy();
    expect(screen.queryByRole("form", { name: "Set a user's values" })).toBeNull();
  });
});
