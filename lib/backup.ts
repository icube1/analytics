import {
  listStatementsFromDb,
  readPortfolioFromDb,
  saveAllStatementsToDb,
  writePortfolioToDb,
  type StatementRecord,
} from "./browser-idb";
import {
  FULL_BACKUP_FORMAT_VERSION,
  BACKUP_FORMAT_VERSION,
  LAST_BACKUP_STORAGE_KEY,
  isAnalyticsBackup,
  isFullAnalyticsBackup,
  type AnalyticsBackup,
  type AnalyticsFullBackup,
  type AnyAnalyticsBackup,
} from "./backup-types";
import { clientApiFetch } from "./platform-api";
import { normalizeCustomAssets } from "./custom-assets";
import {
  combinedReportFromAccounts,
  normalizeBrokerAccounts,
} from "./merge-broker-reports";
import { normalizeCompoundParams } from "./normalize-compound-params";
import {
  DEFAULT_DOCUMENT,
  type PortfolioDocument,
} from "./portfolio-types";

export {
  isAnalyticsBackup,
  isFullAnalyticsBackup,
  type AnalyticsBackup,
  type AnalyticsFullBackup,
  type AnyAnalyticsBackup,
};

function normalizePortfolioDocument(
  data: Partial<PortfolioDocument>,
): PortfolioDocument {
  const lastBrokerFileName =
    data.lastBrokerFileName ?? DEFAULT_DOCUMENT.lastBrokerFileName;
  const brokerAccounts = normalizeBrokerAccounts(
    data.brokerAccounts,
    data.brokerReport ?? null,
    lastBrokerFileName,
  );
  return {
    ...DEFAULT_DOCUMENT,
    ...data,
    version: 1,
    customAssets: normalizeCustomAssets(data.customAssets),
    compoundParams: normalizeCompoundParams({
      ...DEFAULT_DOCUMENT.compoundParams,
      ...data.compoundParams,
    }),
    brokerAccounts,
    brokerReport: combinedReportFromAccounts(brokerAccounts),
    brokerSnapshots: data.brokerSnapshots ?? [],
    debtBalanceHistory: data.debtBalanceHistory ?? [],
    forecastPlans: data.forecastPlans ?? [],
    lastBrokerFileName,
    updatedAt: data.updatedAt ?? new Date().toISOString(),
  };
}

export async function exportAnalyticsBackup(): Promise<AnalyticsBackup> {
  const stored = await readPortfolioFromDb<PortfolioDocument>();
  const portfolio = normalizePortfolioDocument(stored ?? DEFAULT_DOCUMENT);
  const statements = await listStatementsFromDb();

  return {
    formatVersion: BACKUP_FORMAT_VERSION,
    exportedAt: new Date().toISOString(),
    portfolio,
    statements,
  };
}

/**
 * Полный бэкап: берём снимок сервера (все портфели + все выписки).
 * Если сервер недоступен — падаем на локальный снимок из браузера.
 */
export async function exportFullBackup(): Promise<AnalyticsFullBackup> {
  try {
    const response = await clientApiFetch("/api/backup/full", { cache: "no-store" });
    if (response.ok) {
      const parsed: unknown = await response.json();
      if (isFullAnalyticsBackup(parsed)) return parsed;
    }
  } catch {
    // офлайн — ниже соберём локальную копию
  }

  const local = await exportAnalyticsBackup();
  return {
    formatVersion: FULL_BACKUP_FORMAT_VERSION,
    exportedAt: local.exportedAt,
    activePortfolioId: local.portfolio.id ?? "default",
    portfolios: [local.portfolio],
    statements: local.statements,
  };
}

export async function parseBackupFile(file: File): Promise<AnyAnalyticsBackup> {
  let parsed: unknown;
  try {
    parsed = JSON.parse(await file.text());
  } catch {
    throw new Error("Файл не является корректным JSON");
  }

  if (!isAnalyticsBackup(parsed)) {
    throw new Error(
      "Неверный формат бэкапа. Ожидается файл, экспортированный из этого приложения.",
    );
  }

  return parsed;
}

async function importFullAnalyticsBackup(
  backup: AnalyticsFullBackup,
): Promise<void> {
  const activeId = backup.activePortfolioId ?? "default";
  const active =
    backup.portfolios.find((doc) => doc.id === activeId) ??
    backup.portfolios.find((doc) => doc.id === "default") ??
    backup.portfolios[0];
  const portfolio = normalizePortfolioDocument(active ?? DEFAULT_DOCUMENT);
  const statements: StatementRecord[] = backup.statements.map((record) => ({
    fileName: record.fileName,
    content: record.content,
  }));

  // Локально применяем сразу, чтобы восстановление работало и без сети.
  await writePortfolioToDb(portfolio);
  await saveAllStatementsToDb(statements);
  clearLegacyPortfolioStorage();

  // Сервер — авторитетно, полным снимком (портфели + выписки).
  try {
    const response = await clientApiFetch("/api/backup/import", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(backup),
    });
    if (!response.ok) {
      throw new Error(`HTTP ${response.status}`);
    }
  } catch {
    // Без сети сервер догонит при следующем сохранении (merge безопасен).
  }
}

export async function importAnalyticsBackup(
  backup: AnyAnalyticsBackup,
): Promise<void> {
  if (isFullAnalyticsBackup(backup)) {
    await importFullAnalyticsBackup(backup);
    return;
  }

  const portfolio = normalizePortfolioDocument(backup.portfolio);
  const statements: StatementRecord[] = backup.statements.map((record) => ({
    fileName: record.fileName,
    content: record.content,
  }));

  await writePortfolioToDb(portfolio);
  await saveAllStatementsToDb(statements);
  clearLegacyPortfolioStorage();
}

function clearLegacyPortfolioStorage(): void {
  if (typeof window === "undefined") return;
  localStorage.removeItem("analytics-portfolio-v1");
}

export function downloadAnalyticsBackup(backup: AnyAnalyticsBackup): void {
  const blob = new Blob([JSON.stringify(backup, null, 2)], {
    type: "application/json;charset=utf-8",
  });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  const date = backup.exportedAt.slice(0, 10);
  anchor.href = url;
  anchor.download = `analytics-backup-${date}.json`;
  anchor.click();
  URL.revokeObjectURL(url);
}

export function markBackupCompleted(exportedAt: string): void {
  if (typeof window === "undefined") return;
  localStorage.setItem(LAST_BACKUP_STORAGE_KEY, exportedAt);
}

export function readLastBackupAt(): string | null {
  if (typeof window === "undefined") return null;
  return localStorage.getItem(LAST_BACKUP_STORAGE_KEY);
}

export async function hasLocalPortfolioData(): Promise<boolean> {
  const portfolio = await readPortfolioFromDb<PortfolioDocument>();
  const statements = await listStatementsFromDb();
  return portfolio != null || statements.length > 0;
}
