import { describe, expect, it } from "vitest";

import { inboxHref, inboxNotice, isTaskDecision, recordFields } from "./inbox";

describe("isTaskDecision", () => {
  it("accepts only the three decisions", () => {
    expect(["approve", "reject", "return"].every(isTaskDecision)).toBe(true);
    for (const bad of ["", "Approve", "cancel", "escalate", "approve "]) {
      expect(isTaskDecision(bad)).toBe(false);
    }
  });
});

describe("inboxHref", () => {
  it("builds the inbox URL with an optional notice", () => {
    expect(inboxHref("purchase-request")).toBe("/apps/purchase-request/inbox");
    expect(inboxHref("purchase-request", { done: "approved", key: "42" })).toBe(
      "/apps/purchase-request/inbox?done=approved&key=42",
    );
  });
});

describe("inboxNotice", () => {
  it("maps known codes to text", () => {
    expect(inboxNotice("approved", undefined, "42")).toEqual({ kind: "success", text: "Request 42 is approved." });
    expect(inboxNotice("forwarded", undefined, undefined)?.text).toContain("moved on to the next approver");
    expect(inboxNotice(undefined, "not_assigned", undefined)).toEqual({
      kind: "error",
      text: "This task is not assigned to you.",
    });
    expect(inboxNotice(undefined, undefined, undefined)).toBeNull();
  });

  it("never shows text from the URL", () => {
    const notice = inboxNotice("<script>", "<b>pwned</b>", "1");
    expect(notice).toEqual({ kind: "error", text: "The decision could not be saved. Try again." });
  });
});

describe("recordFields", () => {
  it("formats values and caps the count", () => {
    expect(recordFields({ request_number: "PR-00001", amount: "1000000", note: null, tags: ["a"] })).toEqual([
      ["request number", "PR-00001"],
      ["amount", "1000000"],
      ["note", "—"],
      ["tags", '["a"]'],
    ]);
    const many = Object.fromEntries(Array.from({ length: 20 }, (_, i) => [`c${i}`, i]));
    expect(recordFields(many)).toHaveLength(12);
  });
});
