import { describe, expect, it } from "vitest";

import { addDays, delegateName, delegationNotice, delegationWindow, todayIn, zonedMidnight } from "./delegation";

describe("delegation dates", () => {
  it("starts a day at midnight in the application's time zone", () => {
    expect(zonedMidnight("2026-12-14", "Asia/Jakarta")?.toISOString()).toBe("2026-12-13T17:00:00.000Z");
    expect(zonedMidnight("2026-12-14", "UTC")?.toISOString()).toBe("2026-12-14T00:00:00.000Z");
    // Daylight saving: New York is UTC-4 in July, UTC-5 in December.
    expect(zonedMidnight("2026-07-01", "America/New_York")?.toISOString()).toBe("2026-07-01T04:00:00.000Z");
    expect(zonedMidnight("2026-12-01", "America/New_York")?.toISOString()).toBe("2026-12-01T05:00:00.000Z");
  });

  it("refuses dates that do not exist and bad zones", () => {
    expect(zonedMidnight("2026-02-30", "UTC")).toBeNull();
    expect(zonedMidnight("14/12/2026", "UTC")).toBeNull();
    expect(zonedMidnight("2026-12-14", "Not/A_Zone")).toBeNull();
  });

  it("makes an inclusive window of whole days", () => {
    expect(delegationWindow("2026-12-14", "2026-12-20", "Asia/Jakarta")).toEqual({
      starts_at: "2026-12-13T17:00:00.000Z",
      ends_at: "2026-12-20T17:00:00.000Z",
    });
    // One day is a window too; an end before the start is not.
    expect(delegationWindow("2026-12-14", "2026-12-14", "UTC")).toEqual({
      starts_at: "2026-12-14T00:00:00.000Z",
      ends_at: "2026-12-15T00:00:00.000Z",
    });
    expect(delegationWindow("2026-12-14", "2026-12-13", "UTC")).toBeNull();
    expect(delegationWindow("", "2026-12-13", "UTC")).toBeNull();
    expect(delegationWindow("2026-12-14", "", "UTC")).toBeNull();
  });

  it("adds days across months and knows today in a zone", () => {
    expect(addDays("2026-12-28", 7)).toBe("2027-01-04");
    expect(todayIn("Asia/Jakarta", new Date("2026-12-13T18:00:00Z"))).toBe("2026-12-14");
    expect(todayIn("UTC", new Date("2026-12-13T18:00:00Z"))).toBe("2026-12-13");
  });
});

describe("delegation input and notices", () => {
  it("normalises the delegate's user name", () => {
    expect(delegateName("  Fajar ")).toBe("fajar");
    expect(delegateName("")).toBeNull();
    expect(delegateName("two words")).toBeNull();
  });

  it("has text only for known codes", () => {
    expect(delegationNotice(undefined)).toBeNull();
    expect(delegationNotice("delegated")?.kind).toBe("success");
    expect(delegationNotice("revoked")?.kind).toBe("success");
    expect(delegationNotice("delegation_overlap")?.text).toContain("overlaps");
    expect(delegationNotice("<script>")).toEqual({ kind: "error", text: "The delegation could not be saved. Try again." });
  });
});
