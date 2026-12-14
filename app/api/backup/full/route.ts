import { NextResponse } from "next/server";
import { buildFullBackupSnapshot } from "@/lib/backup-server";
import { requireServerAuth } from "@/lib/server-auth";

export const dynamic = "force-dynamic";

/** GET /api/backup/full — полный снимок: все портфели + выписки (сырьё). */
export async function GET(request: Request) {
  const rejected = requireServerAuth(request);
  if (rejected) return rejected;

  try {
    return NextResponse.json(buildFullBackupSnapshot(), {
      headers: { "Cache-Control": "no-store" },
    });
  } catch (error) {
    const message =
      error instanceof Error ? error.message : "Не удалось собрать полный бэкап";
    return NextResponse.json({ error: message }, { status: 500 });
  }
}
