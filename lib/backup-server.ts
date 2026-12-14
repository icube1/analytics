import fs from "node:fs";
import path from "node:path";
import {
  FULL_BACKUP_FORMAT_VERSION,
  type AnalyticsBackup,
  type AnalyticsFullBackup,
} from "./backup-types";
import {
  listPortfolios,
  portfolioDocumentExists,
  readPortfolioDocument,
  sanitizePortfolioId,
  writePortfolioDocument,
} from "./persist-server";
import type { PortfolioDocument, TaxProfile } from "./portfolio-types";
import { ensureDataDir, getDataDir } from "./project-paths";
import {
  readAllStatementFiles,
  replaceAllStatementsOnDisk,
  upsertStatementsOnDisk,
} from "./statements-server";

const MAX_SERVER_BACKUPS = 30;

function getBackupDir(): string {
  return path.join(getDataDir(), "backups");
}

function pruneOldBackups(dir: string): void {
  if (!fs.existsSync(dir)) return;

  const files = fs
    .readdirSync(dir)
    .filter((name) => name.startsWith("analytics-") && name.endsWith(".json"))
    .map((name) => ({
      name,
      fullPath: path.join(dir, name),
      mtime: fs.statSync(path.join(dir, name)).mtimeMs,
    }))
    .sort((a, b) => b.mtime - a.mtime);

  for (const file of files.slice(MAX_SERVER_BACKUPS)) {
    fs.unlinkSync(file.fullPath);
  }
}

/** Налоговый профиль не затираем пустым: зарплата/год живут только здесь. */
function pickTaxProfile(
  incoming: TaxProfile | undefined,
  existing: TaxProfile | undefined,
): TaxProfile | undefined {
  const incomingFilled =
    !!incoming &&
    ((incoming.annualIncome ?? 0) > 0 || typeof incoming.taxYear === "number");
  if (!incomingFilled) return existing ?? incoming;
  return { ...(existing ?? {}), ...incoming };
}

/** Пустой список из «чужого» браузера не должен стирать серверные данные. */
function nonEmptyArray<T>(incoming: T[] | undefined, existing: T[] | undefined): T[] {
  if (Array.isArray(incoming) && incoming.length > 0) return incoming;
  return Array.isArray(existing) ? existing : incoming ?? [];
}

function hasCustomAssets(assets: PortfolioDocument["customAssets"] | undefined): boolean {
  if (!assets) return false;
  return (assets.items?.length ?? 0) > 0 || (assets.otherDebts?.length ?? 0) > 0;
}

/**
 * Слияние документа из браузера (push) с серверной копией:
 * непустые значения клиента побеждают, пустые — оставляем серверные.
 */
function mergePushedDocument(
  existing: PortfolioDocument | null,
  incoming: PortfolioDocument,
  id: string,
): PortfolioDocument {
  const base: PortfolioDocument = { ...incoming, id };
  if (!existing) return base;

  return {
    ...existing,
    ...base,
    id,
    title: base.title ?? existing.title,
    groupId: base.groupId ?? existing.groupId,
    taxProfile: pickTaxProfile(base.taxProfile, existing.taxProfile),
    customAssets: hasCustomAssets(base.customAssets)
      ? base.customAssets
      : existing.customAssets,
    brokerReport: base.brokerReport ?? existing.brokerReport,
    brokerAccounts: nonEmptyArray(base.brokerAccounts, existing.brokerAccounts),
    brokerSnapshots: nonEmptyArray(base.brokerSnapshots, existing.brokerSnapshots),
    debtBalanceHistory: nonEmptyArray(
      base.debtBalanceHistory,
      existing.debtBalanceHistory,
    ),
    forecastPlans: nonEmptyArray(base.forecastPlans, existing.forecastPlans),
    lastBrokerFileName: base.lastBrokerFileName || existing.lastBrokerFileName,
  };
}

export function saveServerBackup(backup: AnalyticsBackup): string {
  ensureDataDir();
  const backupDir = getBackupDir();
  fs.mkdirSync(backupDir, { recursive: true });

  const safeStamp = backup.exportedAt.replace(/[:.]/g, "-");
  const fileName = `analytics-${safeStamp}.json`;
  const filePath = path.join(backupDir, fileName);

  fs.writeFileSync(filePath, `${JSON.stringify(backup, null, 2)}\n`, "utf-8");

  const id = sanitizePortfolioId(backup.portfolio?.id ?? "default");
  const existing = portfolioDocumentExists(id) ? readPortfolioDocument(id) : null;
  writePortfolioDocument(mergePushedDocument(existing, backup.portfolio, id));
  // Только upsert: выписки, которых нет в этом браузере, с сервера не удаляются.
  upsertStatementsOnDisk(backup.statements ?? []);
  pruneOldBackups(backupDir);

  return filePath;
}

/** Полный снимок сервера: все портфели + содержимое всех CSV-выписок. */
export function buildFullBackupSnapshot(): AnalyticsFullBackup {
  const listed = listPortfolios();
  const documents = listed.length > 0 ? listed : [readPortfolioDocument("default")];
  const active =
    documents.find((doc) => doc.id === "default")?.id ?? documents[0]?.id ?? "default";

  return {
    formatVersion: FULL_BACKUP_FORMAT_VERSION,
    exportedAt: new Date().toISOString(),
    activePortfolioId: active,
    portfolios: documents,
    statements: readAllStatementFiles(),
  };
}

/** Восстановление полного снимка: портфели перезаписываются, выписки заменяются. */
export function applyFullBackup(backup: AnalyticsFullBackup): {
  portfolios: number;
  statements: number;
} {
  ensureDataDir();
  const documents = backup.portfolios ?? [];

  for (const doc of documents) {
    const id = sanitizePortfolioId(doc.id ?? "default");
    const existing = portfolioDocumentExists(id) ? readPortfolioDocument(id) : null;
    const next: PortfolioDocument = {
      ...doc,
      id,
      version: 1,
      taxProfile: pickTaxProfile(doc.taxProfile, existing?.taxProfile),
    };
    writePortfolioDocument(next);
  }

  const statements = backup.statements ?? [];
  replaceAllStatementsOnDisk(statements);

  return { portfolios: documents.length, statements: statements.length };
}
