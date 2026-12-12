import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { diffLines, hunks, type Change } from "@/lib/builder/diff";
import type { VersionInfo } from "@/lib/types";

import { ChangeList, CompareForm, defaultPair, YamlDiff } from "./version-diff";

afterEach(cleanup);

const version = (revision: number, status: VersionInfo["status"]): VersionInfo =>
  ({
    revision,
    status,
    version: `1.0.${revision}`,
    schema_version: "1.1",
    checksum: `c${revision}`,
    created_by: "admin",
    created_at: "2026-12-12T00:00:00Z",
    updated_at: "2026-12-12T00:00:00Z",
    published_at: null,
  });

describe("version diff (E08-013)", () => {
  it("compares the newest revision with the one before it by default", () => {
    expect(defaultPair([version(1, "superseded"), version(3, "draft"), version(2, "published")])).toEqual({ from: 2, to: 3 });
    expect(defaultPair([version(1, "draft")])).toBeNull();
  });

  it("offers every revision in a GET form that works without JavaScript", () => {
    render(<CompareForm slug="demo app" versions={[version(1, "superseded"), version(2, "draft")]} from={1} to={2} />);
    const form = screen.getByRole("form", { name: "Compare revisions" });
    expect(form.getAttribute("method")).toBe("get");
    expect(form.getAttribute("action")).toBe("/builder/apps/demo%20app/diff");
    expect((within(form).getByLabelText("From") as HTMLSelectElement).value).toBe("1");
    expect((within(form).getByLabelText("To") as HTMLSelectElement).value).toBe("2");
    expect(within(form).getAllByRole("option").map((o) => o.textContent)).toEqual([
      "r2 (draft)",
      "r1 (superseded)",
      "r2 (draft)",
      "r1 (superseded)",
    ]);
  });

  it("lists each change with its component, place and properties", () => {
    const changes: Change[] = [
      { kind: "added", object: "page", id: "about", where: "", fields: [] },
      { kind: "changed", object: "item", id: "amount", where: "page request_form, region header", fields: ["label", "required"] },
      { kind: "removed", object: "validation", id: "amount_positive", where: "page request_form", fields: [] },
    ];
    render(<ChangeList changes={changes} />);
    const rows = within(screen.getByRole("table", { name: "Changed components" })).getAllByRole("row").slice(1);
    expect(rows.map((r) => within(r).getAllByRole("cell").map((c) => c.textContent))).toEqual([
      ["Added", "Page", "about", "Application", ""],
      ["Changed", "Item", "amount", "page request_form, region header", "label, required"],
      ["Removed", "Validation", "amount_positive", "page request_form", ""],
    ]);
  });

  it("says so when nothing changed", () => {
    render(<ChangeList changes={[]} />);
    expect(screen.getByText("The two revisions define the same application.")).toBeTruthy();
    cleanup();
    render(<YamlDiff hunks={[]} from={1} to={2} />);
    expect(screen.getByText("The YAML of r1 and r2 is the same.")).toBeTruthy();
  });

  it("marks added and removed YAML lines; the text is shown as text, never as markup", () => {
    const groups = hunks(diffLines("label: Amount\nrequired: true\n", "label: <b>Total</b>\nrequired: true\n"));
    const { container } = render(<YamlDiff hunks={groups} from={1} to={2} />);
    expect(screen.getByLabelText("YAML changes from r1 to r2")).toBeTruthy();
    expect([...container.querySelectorAll("[data-line]")].map((l) => `${l.getAttribute("data-line")}|${l.textContent}`)).toEqual([
      "remove|- label: Amount",
      "add|+ label: <b>Total</b>",
      "same|  required: true",
    ]);
    expect(container.querySelector("b")).toBeNull();
  });
});
