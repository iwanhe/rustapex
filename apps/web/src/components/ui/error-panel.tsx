import { ApiError } from "@/lib/api";

const hints: Record<string, string> = {
  server_unreachable: "Start the server with `rustapex server --migrate` or `docker compose up`.",
  forbidden:
    "Your account has no role that allows this. Ask an administrator: the Builder needs a platform role (ADMIN, DEVELOPER or AUDITOR), an application page needs one of its roles.",
  unauthorized: "Your session has ended. Sign in again.",
};

export function ErrorPanel({ error }: { error: unknown }) {
  const apiError = error instanceof ApiError ? error : null;
  return (
    <div role="alert" className="rounded-lg border border-rose-200 bg-rose-50 p-4 text-sm text-rose-900">
      <p className="font-semibold">{apiError ? apiError.message : "Unexpected error"}</p>
      {apiError && hints[apiError.code] && <p className="mt-1 text-rose-800">{hints[apiError.code]}</p>}
    </div>
  );
}
