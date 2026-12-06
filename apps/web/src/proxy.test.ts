import { describe, expect, it } from "vitest";

import { isAuthorized } from "./proxy";

const basic = (user: string, pass: string) => `Basic ${btoa(`${user}:${pass}`)}`;

describe("builder basic auth", () => {
  it("accepts admin with the configured password", () => {
    expect(isAuthorized(basic("admin", "s3cret:with:colons"), "s3cret:with:colons")).toBe(true);
  });

  it("rejects wrong user, wrong password and malformed headers", () => {
    expect(isAuthorized(basic("root", "pw"), "pw")).toBe(false);
    expect(isAuthorized(basic("admin", "nope"), "pw")).toBe(false);
    expect(isAuthorized(basic("admin", "pw-longer"), "pw")).toBe(false);
    expect(isAuthorized(null, "pw")).toBe(false);
    expect(isAuthorized("Bearer abc", "pw")).toBe(false);
    expect(isAuthorized("Basic %%%not-base64", "pw")).toBe(false);
    expect(isAuthorized(`Basic ${btoa("no-separator")}`, "pw")).toBe(false);
  });
});
