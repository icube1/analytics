import { NextResponse } from "next/server";
import { applyFullBackup } from "@/lib/backup-server";
import { isFullAnalyticsBackup } from "@/lib/backup";
import {
  rejectOversizedPrivateRequest,
  requireServerAuth,
} from "@/lib/server-auth";

export const dynamic = "force-dynamic";

/** POST /api/backup/import — восстановление полного снимка (v2). */
export async function POST(request: Request) {
  const rejected =
    requireServerAuth(request) ?? rejectOversizedPrivateRequest(request);
  if (rejected) return rejected;

  try {
    const body: unknown = await request.json();

    if (!isFullAnalyticsBackup(body)) {
      return NextResponse.json(
        { error: "Неверный формат полного бэкапа" },
        { status: 400 },
      );
    }

    const applied = applyFullBackup(body);

    return NextResponse.json({
      ok: true,
      exportedAt: body.exportedAt,
      ...applied,
    });
  } catch (error) {
    const message =
      error instanceof Error ? error.message : "Не удалось восстановить бэкап";
    return NextResponse.json({ error: message }, { status: 500 });
  }
}
