import Link from "next/link";

export default function NotFound() {
  return (
    <main className="mx-auto flex w-full max-w-lg flex-1 flex-col justify-center gap-3 px-6 py-16">
      <p className="text-sm font-medium text-orange-700">404</p>
      <h1 className="text-2xl font-semibold">Not found</h1>
      <p className="text-slate-600">The application or page does not exist, or it has not been published.</p>
      <Link href="/" className="text-sm font-medium text-orange-700 hover:underline">
        ← Home
      </Link>
    </main>
  );
}
