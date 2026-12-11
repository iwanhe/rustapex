import "server-only";

import { redirect } from "next/navigation";

import { ApiError } from "@/lib/api";

/**
 * Sends the browser back to sign-in when the server says the session is missing or has
 * ended (401). Any other error is left to the caller (403 = the account has no platform role).
 */
export function signInAgainOn401(error: unknown, next: string): void {
  if (error instanceof ApiError && error.status === 401) {
    redirect(`/login?${new URLSearchParams({ error: "expired", next }).toString()}`);
  }
}
