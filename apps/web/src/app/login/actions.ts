"use server";

import { cookies } from "next/headers";
import { redirect } from "next/navigation";

import { getSession, login, logout } from "@/lib/api";
import { SESSION_COOKIE, safeNext } from "@/lib/auth-shared";

/**
 * Server Actions for sign-in and sign-out. Next.js only runs them for same-origin POSTs
 * (Origin must match Host), which is the CSRF protection for this form; the Rust API has
 * its own token-based protection for direct calls.
 */

export async function signIn(formData: FormData): Promise<void> {
  const username = String(formData.get("username") ?? "");
  const password = String(formData.get("password") ?? "");
  const next = safeNext(String(formData.get("next") ?? "/"));

  const result = await login(username, password);
  if (!result.ok) {
    const params = new URLSearchParams({ error: result.code, next });
    if (result.retryAfter) params.set("retry", result.retryAfter);
    redirect(`/login?${params.toString()}`);
  }
  (await cookies()).set(SESSION_COOKIE, result.cookie.token, {
    httpOnly: true,
    secure: true,
    sameSite: "lax",
    path: "/",
    maxAge: result.cookie.maxAge,
  });
  redirect(next);
}

export async function signOut(): Promise<void> {
  const session = await getSession().catch(() => null);
  if (session) {
    // The cookie is removed below whatever happens; a failed server call is only logged.
    await logout(session.csrf_token).catch((error: unknown) => {
      console.error("sign-out request failed", error);
    });
  }
  (await cookies()).delete({ name: SESSION_COOKIE, path: "/", secure: true });
  redirect("/login");
}
