import type { Metadata } from "next";
import { Suspense } from "react";

import { loginErrorMessage, safeNext } from "@/lib/auth-shared";

import { signIn } from "./actions";

export const metadata: Metadata = { title: "Sign in" };

/** Sign-in page (E07-003). Works without JavaScript: a plain form posting a Server Action. */
export default function LoginPage({ searchParams }: PageProps<"/login">) {
  return (
    <main className="mx-auto flex w-full max-w-sm flex-1 flex-col justify-center gap-6 px-6 py-16">
      <div>
        <p className="text-sm font-medium uppercase tracking-widest text-orange-700">RustAPEX</p>
        <h1 className="mt-2 text-2xl font-semibold">Sign in</h1>
      </div>
      <Suspense fallback={<LoginForm next="/" error={null} />}>
        <LoginFormFromQuery searchParams={searchParams} />
      </Suspense>
    </main>
  );
}

async function LoginFormFromQuery({
  searchParams,
}: {
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const q = await searchParams;
  const first = (v: string | string[] | undefined) => (Array.isArray(v) ? v[0] : v);
  return <LoginForm next={safeNext(q.next)} error={loginErrorMessage(first(q.error), first(q.retry))} />;
}

function LoginForm({ next, error }: { next: string; error: string | null }) {
  return (
    <form action={signIn} className="flex flex-col gap-4">
      {error && (
        <p role="alert" className="rounded-md border border-rose-200 bg-rose-50 px-3 py-2 text-sm text-rose-900">
          {error}
        </p>
      )}
      <input type="hidden" name="next" value={next} />
      <label className="flex flex-col gap-1 text-sm font-medium">
        Username
        <input
          name="username"
          autoComplete="username"
          required
          maxLength={200}
          autoCapitalize="none"
          spellCheck={false}
          className="rounded-md border border-slate-300 bg-white px-3 py-2 font-normal"
        />
      </label>
      <label className="flex flex-col gap-1 text-sm font-medium">
        Password
        <input
          name="password"
          type="password"
          autoComplete="current-password"
          required
          maxLength={1024}
          className="rounded-md border border-slate-300 bg-white px-3 py-2 font-normal"
        />
      </label>
      <button
        type="submit"
        className="rounded-md bg-slate-900 px-4 py-2 text-sm font-medium text-white hover:bg-slate-700"
      >
        Sign in
      </button>
    </form>
  );
}
