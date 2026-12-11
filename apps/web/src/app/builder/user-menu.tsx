import { connection } from "next/server";

import { signOut } from "@/app/login/actions";
import { getSession } from "@/lib/api";

/** The signed-in Builder user, their platform roles and a sign-out button. */
export async function UserMenu() {
  await connection();
  const session = await getSession().catch(() => null);
  if (!session) return null;
  const roles = session.platform_roles.length > 0 ? session.platform_roles.join(", ") : "no platform role";
  return (
    <form action={signOut} className="flex items-center gap-3 text-sm">
      <span className="text-slate-600" data-testid="signed-in-user">
        {session.user.display_name ?? session.user.username}
        <span className="ml-2 text-xs text-slate-400">{roles}</span>
      </span>
      <button type="submit" className="rounded-md border border-slate-300 px-2 py-1 hover:bg-slate-100">
        Sign out
      </button>
    </form>
  );
}
