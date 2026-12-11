import { describe, expect, it } from "vitest";

import { signInRedirect } from "./proxy";

const token = "ab".repeat(32);

describe("builder sign-in gate", () => {
  it("lets requests with a session cookie through (the server checks it)", () => {
    expect(signInRedirect("/builder", "", token)).toBeNull();
    expect(signInRedirect("/builder/apps/hello", "?x=1", token)).toBeNull();
  });

  it("sends everyone else to sign-in and back", () => {
    expect(signInRedirect("/builder", "", undefined)).toBe("/login?next=%2Fbuilder");
    expect(signInRedirect("/builder/apps/hello", "?tab=versions", undefined)).toBe(
      "/login?next=%2Fbuilder%2Fapps%2Fhello%3Ftab%3Dversions",
    );
  });

  it("ignores malformed cookies and Basic credentials", () => {
    expect(signInRedirect("/builder", "", "")).not.toBeNull();
    expect(signInRedirect("/builder", "", "not-a-session")).not.toBeNull();
    expect(signInRedirect("/builder", "", `${token}0`)).not.toBeNull();
    expect(signInRedirect("/builder", "", token.toUpperCase())).not.toBeNull();
  });
});
