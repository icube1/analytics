import { NextResponse } from "next/server";
import { applyFullBackup, saveServerBackup } from "@/lib/backup-server";
import { isAnalyticsBackup, isFullAnalyticsBackup } from "@/lib/backup";
import {
  rejectOversizedPrivateRequest,
  requireServerAuth,
} from "@/lib/server-auth";

export const dynamic = "force-dynamic";

export async function POST(request: Request) {
  const rejected =
    requireServerAuth(request) ?? rejectOversizedPrivateRequest(request);
  if (rejected) return rejected;

  try {
    const body: unknown = await request.json();

    if (!isAnalyticsBackup(body)) {
      return NextResponse.json(
        { error: "Неверный формат бэкапа" },
        { status: 400 },
      );
    }

    if (isFullAnalyticsBackup(body)) {
      const applied = applyFullBackup(body);
      return NextResponse.json({
        ok: true,
        formatVersion: body.formatVersion,
        exportedAt: body.exportedAt,
        ...applied,
      });
    }

    const filePath = saveServerBackup(body);

    return NextResponse.json({
      ok: true,
      filePath,
      exportedAt: body.exportedAt,
    });
  } catch (error) {
    const message =
      error instanceof Error ? error.message : "Не удалось сохранить бэкап";
    return NextResponse.json({ error: message }, { status: 500 });
  }
}
