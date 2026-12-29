import { describe, expect, it } from "vitest";

import { auditCursor, auditData, auditFilters, auditObject, auditQuery, type AuditEntry } from "./audit";

const entry: AuditEntry = {
  id: "0194a0a0-0000-7000-8000-000000000001",
  created_at: "2026-12-29T02:00:00Z",
  application: null,
  actor: "bob",
  actor_id: null,
  action: "login_failed",
  object_type: "security",
  object_id: "bob",
  old_data: null,
  new_data: { reason: "invalid_password" },
  ip_address: "203.0.113.7",
  correlation_id: null,
};

describe("audit filters", () => {
  it("keeps known, non-empty filters only", () => {
    expect(
      auditFilters({
        application: " orders ",
        actor: "",
        action: ["a", "b"],
        object_type: "row",
        sort: "actor",
        before: "x",
      }),
    ).toEqual({ application: "orders", object_type: "row" });
  });

  it("accepts dates only as YYYY-MM-DD", () => {
    expect(auditFilters({ from: "2026-12-28", to: "29/12/2026" })).toEqual({ from: "2026-12-28" });
  });

  it("caps long values", () => {
    expect(auditFilters({ actor: "x".repeat(500) }).actor).toHaveLength(200);
  });

  it("builds the query string with the cursor", () => {
    expect(auditQuery({ actor: "rina", action: "workflow_approve" })).toBe("actor=rina&action=workflow_approve");
    expect(auditQuery({ application: "a&b=c" }, entry.id)).toBe(`application=a%26b%3Dc&before=${entry.id}`);
    expect(auditQuery({})).toBe("");
  });

  it("takes the cursor only when it is an entry id", () => {
    expect(auditCursor({ before: entry.id })).toBe(entry.id);
    expect(auditCursor({ before: "1 or 1=1" })).toBeNull();
    expect(auditCursor({})).toBeNull();
  });
});

describe("audit entries", () => {
  it("names the object", () => {
    expect(auditObject(entry)).toBe("security bob");
    expect(auditObject({ ...entry, object_id: null })).toBe("security");
  });

  it("shows data as JSON text", () => {
    expect(auditData(entry.new_data)).toBe('{\n  "reason": "invalid_password"\n}');
    expect(auditData(entry.old_data)).toBeNull();
    expect(auditData("<script>")).toBe('"<script>"');
  });
});
