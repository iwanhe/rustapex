import { describe, expect, it } from "vitest";

import type { Definition, Edit } from "./definition";
import {
  accessLabel,
  addUserAttribute,
  describeCondition,
  emptyPolicy,
  policyFromForm,
  policyInput,
  removeRowPolicy,
  removeUserAttribute,
  saveRowPolicy,
  splitValues,
  type PolicyInput,
} from "./row-policies";

const app = (schema = "1.9"): Definition => ({
  schema_version: schema as Definition["schema_version"],
  application: {
    id: "app_rows",
    name: "Rows",
    slug: "rows",
    version: "0.1.0",
    security: { roles: ["APP_USER", "AUDITOR"], user_attributes: ["department"] },
  },
  datasources: { primary: { type: "postgres", connection_secret: "RUSTAPEX_DB_PRIMARY" } },
  pages: [{ id: "home", page_number: 1, name: "Home", path: "/" }],
  row_policies: [
    {
      id: "own_department",
      datasource: "primary",
      table: "requests",
      conditions: [{ column: "department", attribute: "department" }],
    },
  ],
});

const drafts = (): PolicyInput => ({
  id: "change_drafts",
  description: "",
  datasource: "primary",
  schema: "",
  table: "requests",
  read: false,
  write: true,
  bypassRoles: ["AUDITOR"],
  conditions: [
    { column: "status", operator: "in", source: "values", attribute: "", values: "DRAFT, RETURNED\nDRAFT" },
    { column: "locked_at", operator: "is_null", source: "values", attribute: "", values: "ignored" },
  ],
});

const ok = (edit: Edit) => {
  if (!edit.ok) throw new Error(edit.message);
  return edit.definition;
};
const refused = (edit: Edit) => {
  if (edit.ok) throw new Error("expected a refusal");
  return edit.message;
};

describe("saveRowPolicy", () => {
  it("adds a write-only policy with fixed values and a null test", () => {
    const def = ok(saveRowPolicy(app(), null, drafts()));
    expect(def.row_policies?.[1]).toEqual({
      id: "change_drafts",
      datasource: "primary",
      table: "requests",
      applies_to: ["write"],
      bypass_roles: ["AUDITOR"],
      conditions: [
        { column: "status", values: ["DRAFT", "RETURNED"] },
        { column: "locked_at", operator: "is_null" },
      ],
    });
  });

  it("writes a policy for reading and writing without applies_to", () => {
    const input = { ...drafts(), read: true, write: true };
    const def = ok(saveRowPolicy(app(), null, input));
    expect(def.row_policies?.[1]).not.toHaveProperty("applies_to");
  });

  it("moves an older document to 1.9 only when 1.9 features are used", () => {
    expect(ok(saveRowPolicy(app("1.6"), null, drafts())).schema_version).toBe("1.9");
    const plain: PolicyInput = {
      ...drafts(),
      read: true,
      write: true,
      conditions: [{ column: "owner", operator: "in", source: "username", attribute: "", values: "" }],
    };
    const def = ok(saveRowPolicy(app("1.6"), null, plain));
    expect(def.schema_version).toBe("1.6");
    expect(def.row_policies?.[1].conditions).toEqual([{ column: "owner", username: true }]);
  });

  it("leaves a newer document at its version", () => {
    expect(ok(saveRowPolicy(app("1.10"), null, drafts())).schema_version).toBe("1.10");
    expect(ok(saveRowPolicy(app("1.11"), null, drafts())).schema_version).toBe("1.11");
  });

  it("resets an unknown theme when it upgrades past 1.6, as the server's migration does", () => {
    const old = app("1.5");
    old.application.settings = { theme: "corporate" };
    const def = ok(saveRowPolicy(old, null, drafts()));
    expect(def.application.settings?.theme).toBe("default");
  });

  it("replaces the policy it edits, under a new id too", () => {
    const input = policyInput(app().row_policies![0]);
    input.id = "department_rows";
    input.read = true;
    input.write = false;
    const def = ok(saveRowPolicy(app(), "own_department", input));
    expect(def.row_policies?.map((p) => p.id)).toEqual(["department_rows"]);
    expect(def.row_policies?.[0].applies_to).toEqual(["read"]);
  });

  it("refuses what the server would refuse", () => {
    const cases: [Partial<PolicyInput>, string][] = [
      [{ id: "Bad Id" }, "policy id"],
      [{ id: "own_department" }, "already exists"],
      [{ datasource: "other" }, "datasource"],
      [{ table: "" }, "table"],
      [{ read: false, write: false }, "reading, writing or both"],
      [{ bypassRoles: ["BOSS"] }, "BOSS"],
      [{ conditions: [] }, "at least one condition"],
      [{ conditions: [{ column: "x", operator: "in", source: "attribute", attribute: "region", values: "" }] }, "region"],
      [{ conditions: [{ column: "x", operator: "not_in", source: "values", attribute: "", values: " , " }] }, "at least one value"],
      [{ conditions: [{ column: "bad col", operator: "in", source: "username", attribute: "", values: "" }] }, "column"],
    ];
    for (const [change, needle] of cases) {
      expect(refused(saveRowPolicy(app(), null, { ...drafts(), ...change }))).toContain(needle);
    }
    expect(refused(saveRowPolicy(app(), "gone", drafts()))).toContain("no longer exists");
    const none = app();
    delete none.datasources;
    expect(refused(saveRowPolicy(none, null, drafts()))).toContain("no datasource yet");
  });
});

describe("the form", () => {
  it("reads a policy and leaves out rows without a column", () => {
    const form = new FormData();
    for (const [k, v] of [
      ["id", "change_drafts"],
      ["datasource", "primary"],
      ["table", "requests"],
      ["applies_write", "on"],
      ["bypass_role", "AUDITOR"],
      ["c0.column", "status"],
      ["c0.operator", "in"],
      ["c0.source", "values"],
      ["c0.values", "DRAFT"],
      ["c1.column", ""],
      ["c2.column", "owner"],
      ["c2.operator", "nonsense"],
      ["c2.source", "username"],
    ]) {
      form.append(k, v);
    }
    const input = policyFromForm(form);
    expect(input).toMatchObject({ id: "change_drafts", read: false, write: true, bypassRoles: ["AUDITOR"] });
    expect(input.conditions.map((c) => [c.column, c.operator, c.source])).toEqual([
      ["status", "in", "values"],
      ["owner", "in", "username"],
    ]);
  });

  it("round-trips a stored policy", () => {
    const def = ok(saveRowPolicy(app(), null, drafts()));
    const stored = def.row_policies![1];
    expect(ok(saveRowPolicy(def, stored.id, policyInput(stored))).row_policies![1]).toEqual(stored);
  });

  it("starts an empty policy on the first datasource and attribute", () => {
    const empty = emptyPolicy(app());
    expect(empty.datasource).toBe("primary");
    expect(empty.conditions[0]).toMatchObject({ source: "attribute", attribute: "department" });
  });
});

describe("words", () => {
  it("describes what a policy limits and its conditions", () => {
    const def = ok(saveRowPolicy(app(), null, drafts()));
    expect(accessLabel(def.row_policies![0])).toBe("Reading and writing");
    expect(accessLabel(def.row_policies![1])).toBe("Writing only");
    expect(def.row_policies![1].conditions.map(describeCondition)).toEqual([
      "status is one of DRAFT, RETURNED",
      "locked_at is empty",
    ]);
    expect(describeCondition({ column: "department", attribute: "department" })).toBe(
      "department is one of the user's department",
    );
    expect(describeCondition({ column: "owner", operator: "not_in", username: true })).toBe(
      "owner is none of the user's name",
    );
  });

  it("splits values on commas and lines", () => {
    expect(splitValues(" a,b\n\nc, a ")).toEqual(["a", "b", "c"]);
  });
});

describe("policies and attributes", () => {
  it("removes a policy, and the list when it is the last", () => {
    const def = ok(removeRowPolicy(app(), "own_department"));
    expect(def).not.toHaveProperty("row_policies");
    expect(refused(removeRowPolicy(app(), "gone"))).toContain("no longer exists");
  });

  it("declares and removes attributes, but not one a policy uses", () => {
    const def = ok(addUserAttribute(app(), "site"));
    expect(def.application.security?.user_attributes).toEqual(["department", "site"]);
    expect(def.application.security?.roles).toEqual(["APP_USER", "AUDITOR"]);
    expect(refused(addUserAttribute(def, "site"))).toContain("already");
    expect(refused(addUserAttribute(def, "Site"))).toContain("lowercase");
    expect(refused(removeUserAttribute(def, "department"))).toContain("own_department");
    expect(ok(removeUserAttribute(def, "site")).application.security?.user_attributes).toEqual(["department"]);
  });

  it("moves a document older than 1.3 to 1.9 to declare an attribute", () => {
    const old = app("1.2");
    delete old.row_policies;
    old.application.security = { roles: ["APP_USER"] };
    expect(ok(addUserAttribute(old, "department")).schema_version).toBe("1.9");
  });
});
