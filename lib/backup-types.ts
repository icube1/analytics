import type { PortfolioDocument } from "./portfolio-types";
import type { StatementRecord } from "./browser-idb";

/** Версия старого (v1) формата: один портфель + выписки. */
export const BACKUP_FORMAT_VERSION = 1 as const;
/** Версия полного (v2) формата: все портфели + все выписки. */
export const FULL_BACKUP_FORMAT_VERSION = 2 as const;

export interface AnalyticsBackup {
  formatVersion: typeof BACKUP_FORMAT_VERSION;
  exportedAt: string;
  portfolio: PortfolioDocument;
  statements: StatementRecord[];
}

export interface AnalyticsFullBackup {
  formatVersion: typeof FULL_BACKUP_FORMAT_VERSION;
  exportedAt: string;
  /** Портфель, который клиент открывает по умолчанию после восстановления. */
  activePortfolioId?: string;
  /** Все портфели сервера (включая default). */
  portfolios: PortfolioDocument[];
  /** Полные тексты CSV-выписок. */
  statements: StatementRecord[];
}

export type AnyAnalyticsBackup = AnalyticsBackup | AnalyticsFullBackup;

export const LAST_BACKUP_STORAGE_KEY = "analytics-last-backup-at";

export function isLegacyAnalyticsBackup(value: unknown): value is AnalyticsBackup {
  if (!value || typeof value !== "object") return false;
  const backup = value as Partial<AnalyticsBackup>;
  return (
    backup.formatVersion === BACKUP_FORMAT_VERSION &&
    typeof backup.exportedAt === "string" &&
    backup.portfolio != null &&
    Array.isArray(backup.statements)
  );
}

export function isFullAnalyticsBackup(value: unknown): value is AnalyticsFullBackup {
  if (!value || typeof value !== "object") return false;
  const backup = value as Partial<AnalyticsFullBackup>;
  if (backup.formatVersion !== FULL_BACKUP_FORMAT_VERSION) return false;
  if (typeof backup.exportedAt !== "string") return false;
  if (!Array.isArray(backup.portfolios) || backup.portfolios.length === 0) return false;
  if (!backup.portfolios.every((doc) => doc != null && typeof doc === "object")) return false;
  if (!Array.isArray(backup.statements)) return false;
  if (
    !backup.statements.every(
      (record) =>
        record != null &&
        typeof record === "object" &&
        typeof record.fileName === "string" &&
        typeof record.content === "string",
    )
  ) {
    return false;
  }
  return true;
}

/** Принимает и старый v1-файл, и полный v2-снимок. */
export function isAnalyticsBackup(value: unknown): value is AnyAnalyticsBackup {
  return isLegacyAnalyticsBackup(value) || isFullAnalyticsBackup(value);
}
