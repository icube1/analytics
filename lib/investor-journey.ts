/**
 * Таймлайн инвестора на реальных данных портфеля.
 *
 * Собирает из брокерских снапшотов, счетов, сценариев прогноза и истории долга
 * историю: динамику капитала, вехи (первый счёт, первая выписка, пороги
 * капитала, снижение долга), доходность (XIRR/P&L) и прогресс к целям.
 * Чистые функции без I/O — тесты в __tests__/investor-journey.test.ts.
 */
import { summarizePortfolio } from "./account-summary";
import {
  calendarMonthFromRuDate,
  formatCalendarMonthLabel,
} from "./broker-deposits";
import { collectDebtObservations } from "./debt-history";
import { getTotalWealth } from "./portfolio-wealth";
import type {
  BrokerBalanceSnapshot,
  BrokerAccountSource,
  PortfolioDocument,
  SavedForecastPlan,
} from "./portfolio-types";

/** Пороги капитала для вех «капитал превысил N ₽». */
export const CAPITAL_MILESTONE_THRESHOLDS = [
  50_000, 100_000, 250_000, 500_000, 1_000_000, 3_000_000, 10_000_000,
] as const;

export interface InvestorSnapshot {
  calendarMonth: string;
  label: string;
  periodEnd: string;
  uploadedAt: string;
  brokerTotal: number;
  customAssetsTotal: number;
  grandTotal: number;
  totalDebt: number;
}

export type InvestorMilestoneKind =
  | "account"
  | "snapshot"
  | "capital"
  | "plan"
  | "debt"
  | "deposit";

export interface InvestorMilestone {
  id: string;
  /** ISO-дата или YYYY-MM для сортировки по времени */
  date: string;
  /** Короткая метка для таймлайна */
  label: string;
  title: string;
  description: string;
  kind: InvestorMilestoneKind;
  amount?: number;
}

export interface PlanProgress {
  planId: string;
  name: string;
  savedAt: string;
  targetBalance: number;
  /** Календарный месяц последней точки плана (горизонт) */
  targetMonth: string;
  /** Текущий капитал относительно цели, % (может быть >100) */
  progressPercent: number | null;
  /** Ожидаемый баланс плана на текущий месяц, если найден */
  expectedBalanceAtMonth: number | null;
  /** Факт − план на текущий месяц */
  deltaToPlan: number | null;
}

export interface InvestorJourney {
  snapshots: InvestorSnapshot[];
  capital: {
    firstTotal: number;
    currentTotal: number;
    growth: number;
    growthPercent: number | null;
    monthsTracked: number;
  } | null;
  returns: {
    invested: number;
    marketValue: number;
    pnl: number;
    pnlPercent: number | null;
    xirr: number | null;
    xirrReliable: boolean;
    unknownAccounts: number;
  } | null;
  debt: {
    current: number;
    peak: number;
    reduced: number;
    paidOff: boolean;
  } | null;
  milestones: InvestorMilestone[];
  planProgress: PlanProgress[];
  nextSteps: string[];
  hasBrokerData: boolean;
  hasSnapshots: boolean;
}

function sortByDate<T extends { date: string }>(items: T[]): T[] {
  return [...items].sort((a, b) => a.date.localeCompare(b.date));
}

function buildSnapshots(
  snapshots: BrokerBalanceSnapshot[],
): InvestorSnapshot[] {
  const byMonth = new Map<string, InvestorSnapshot>();
  const sorted = [...snapshots].sort((a, b) =>
    a.uploadedAt.localeCompare(b.uploadedAt),
  );
  for (const snapshot of sorted) {
    const month = calendarMonthFromRuDate(snapshot.periodEnd);
    const key = month ?? snapshot.periodEnd.slice(0, 7);
    const existing = byMonth.get(key);
    if (existing && snapshot.uploadedAt <= existing.uploadedAt) continue;
    byMonth.set(key, {
      calendarMonth: key,
      label: formatCalendarMonthLabel(key),
      periodEnd: snapshot.periodEnd,
      uploadedAt: snapshot.uploadedAt,
      brokerTotal: snapshot.brokerTotal,
      customAssetsTotal: snapshot.customAssetsTotal,
      grandTotal: snapshot.grandTotal,
      totalDebt: snapshot.totalDebt,
    });
  }
  return [...byMonth.values()].sort((a, b) =>
    a.calendarMonth.localeCompare(b.calendarMonth),
  );
}

function accountLabel(account: BrokerAccountSource): string {
  return account.label ?? account.contract ?? account.fileName;
}

function buildAccountMilestones(
  accounts: BrokerAccountSource[],
): InvestorMilestone[] {
  const milestones: InvestorMilestone[] = [];
  const first = accounts[0];
  if (first) {
    milestones.push({
      id: "account-first",
      date: first.uploadedAt,
      label: "Первый счёт",
      title: `Первый счёт: ${accountLabel(first)}`,
      description: "Начало инвестиционной истории — загружен первый отчёт брокера.",
      kind: "account",
    });
  }
  for (let i = 1; i < accounts.length; i++) {
    const account = accounts[i];
    milestones.push({
      id: `account-${account.id}`,
      date: account.uploadedAt,
      label: "Новый счёт",
      title: `Добавлен счёт: ${accountLabel(account)}`,
      description: "К портфелю подключён ещё один договор.",
      kind: "account",
    });
  }
  return milestones;
}

function buildDepositMilestones(
  snapshots: BrokerBalanceSnapshot[],
): InvestorMilestone[] {
  const byMonth = new Map<string, { date: string; total: number }>();
  const seen = new Set<string>();
  for (const snapshot of [...snapshots].sort((a, b) =>
    a.uploadedAt.localeCompare(b.uploadedAt),
  )) {
    for (const deposit of snapshot.deposits) {
      if (seen.has(deposit.id)) continue;
      seen.add(deposit.id);
      const month = calendarMonthFromRuDate(deposit.date);
      const key = month ?? deposit.date.slice(3, 10);
      const prev = byMonth.get(key) ?? { date: deposit.date, total: 0 };
      byMonth.set(key, { date: prev.date, total: prev.total + deposit.amount });
    }
  }
  const milestones: InvestorMilestone[] = [];
  const sorted = [...byMonth.values()].sort((a, b) =>
    a.date.localeCompare(b.date),
  );
  if (sorted.length > 0) {
    milestones.push({
      id: "deposit-first",
      date: sorted[0].date,
      label: "Первое пополнение",
      title: "Первый взнос на брокерский счёт",
      description: `В ${sorted[0].date.slice(0, 10)} на счёт поступило ${new Intl.NumberFormat(
        "ru-RU",
        { maximumFractionDigits: 0 },
      ).format(sorted[0].total)} ₽.`,
      kind: "deposit",
      amount: sorted[0].total,
    });
  }
  return milestones;
}

function buildCapitalMilestones(
  snapshots: InvestorSnapshot[],
): InvestorMilestone[] {
  const milestones: InvestorMilestone[] = [];
  const hit = new Set<number>();
  for (const snapshot of snapshots) {
    for (const threshold of CAPITAL_MILESTONE_THRESHOLDS) {
      if (hit.has(threshold)) continue;
      if (snapshot.grandTotal >= threshold) {
        hit.add(threshold);
        milestones.push({
          id: `capital-${threshold}`,
          date: snapshot.calendarMonth,
          label: "Рост капитала",
          title: `Капитал превысил ${new Intl.NumberFormat("ru-RU", {
            maximumFractionDigits: 0,
          }).format(threshold)} ₽`,
          description: `По выписке за ${snapshot.label} стоимость портфеля достигла ${new Intl.NumberFormat(
            "ru-RU",
            { maximumFractionDigits: 0 },
          ).format(snapshot.grandTotal)} ₽.`,
          kind: "capital",
          amount: snapshot.grandTotal,
        });
      }
    }
  }
  return milestones;
}

function buildPlanMilestones(
  plans: SavedForecastPlan[],
): InvestorMilestone[] {
  return plans.map((plan) => ({
    id: `plan-${plan.id}`,
    date: plan.savedAt,
    label: "Цель",
    title: `Сохранена цель: ${plan.name}`,
    description: `План до ${new Intl.NumberFormat("ru-RU", {
      maximumFractionDigits: 0,
    }).format(plan.summary.finalBalance)} ₽ (горизонт сценария).`,
    kind: "plan" as const,
    amount: plan.summary.finalBalance,
  }));
}

function buildDebtMilestones(
  debt: { current: number; peak: number; reduced: number; paidOff: boolean },
): InvestorMilestone[] {
  const milestones: InvestorMilestone[] = [];
  if (debt.peak > 0 && debt.reduced > 0) {
    milestones.push({
      id: "debt-reduced",
      date: new Date().toISOString().slice(0, 7),
      label: "Долг снижается",
      title: "Долг сокращён",
      description: `С пика ${new Intl.NumberFormat("ru-RU", {
        maximumFractionDigits: 0,
      }).format(debt.peak)} ₽ погашено ${new Intl.NumberFormat("ru-RU", {
        maximumFractionDigits: 0,
      }).format(debt.reduced)} ₽ тела долга.`,
      kind: "debt",
      amount: debt.reduced,
    });
  }
  if (debt.paidOff && debt.peak > 0) {
    milestones.push({
      id: "debt-paid-off",
      date: new Date().toISOString().slice(0, 7),
      label: "Долг погашен",
      title: "Все долги закрыты",
      description: "Остаток долга достиг нуля — платежи освободились для сбережений.",
      kind: "debt",
    });
  }
  return milestones;
}

function resolvePlanProgress(
  plans: SavedForecastPlan[],
  currentGrandTotal: number,
  currentMonth: string,
): PlanProgress[] {
  return plans.map((plan) => {
    const points = plan.points.filter((point) => point.month > 0);
    const lastPoint = points[points.length - 1];
    const targetBalance =
      lastPoint?.balance ?? plan.summary.finalBalance ?? 0;
    const targetMonth =
      lastPoint?.calendarMonth ??
      plan.points[plan.points.length - 1]?.calendarMonth ??
      "";

    const currentPoint = points.find((point) => {
      const month = point.calendarMonth ?? "";
      return month === currentMonth;
    });

    const progressPercent =
      targetBalance > 0 ? (currentGrandTotal / targetBalance) * 100 : null;
    const expectedBalanceAtMonth = currentPoint?.balance ?? null;
    const deltaToPlan =
      expectedBalanceAtMonth != null
        ? currentGrandTotal - expectedBalanceAtMonth
        : null;

    return {
      planId: plan.id,
      name: plan.name,
      savedAt: plan.savedAt,
      targetBalance,
      targetMonth,
      progressPercent,
      expectedBalanceAtMonth,
      deltaToPlan,
    };
  });
}

export function buildInvestorJourney(
  doc: PortfolioDocument,
  asOf: Date = new Date(),
): InvestorJourney {
  const wealth = getTotalWealth(doc.brokerReport, doc.customAssets);
  const snapshots = buildSnapshots(doc.brokerSnapshots);
  const hasBrokerData =
    wealth.brokerTotal > 0 || doc.brokerAccounts.length > 0;
  const hasSnapshots = snapshots.length > 0;
  // Если объединённый отчёт отсутствует, берём текущий остаток из последнего снапшота
  const latestSnapshot = snapshots[snapshots.length - 1] ?? null;
  const brokerTotal =
    wealth.brokerTotal > 0
      ? wealth.brokerTotal
      : (latestSnapshot?.brokerTotal ?? 0);
  const currentGrandTotal = brokerTotal + wealth.customTotal;
  const currentMonth = `${asOf.getFullYear()}-${String(
    asOf.getMonth() + 1,
  ).padStart(2, "0")}`;

  // Капитал и рост
  let capital: InvestorJourney["capital"] = null;
  if (hasSnapshots) {
    const first = snapshots[0];
    const latest = snapshots[snapshots.length - 1];
    const growth = currentGrandTotal - first.grandTotal;
    capital = {
      firstTotal: first.grandTotal,
      currentTotal: currentGrandTotal,
      growth,
      growthPercent: first.grandTotal > 0 ? (growth / first.grandTotal) * 100 : null,
      monthsTracked: snapshots.length,
    };
  } else if (hasBrokerData) {
    capital = {
      firstTotal: currentGrandTotal,
      currentTotal: currentGrandTotal,
      growth: 0,
      growthPercent: null,
      monthsTracked: 1,
    };
  }

  // Доходность
  let returns: InvestorJourney["returns"] = null;
  if (doc.brokerAccounts.length > 0) {
    const summary = summarizePortfolio(doc.brokerAccounts, {
      asOf: asOf.toISOString().slice(0, 10),
    });
    returns = {
      invested: summary.invested,
      marketValue: summary.marketValue,
      pnl: summary.pnl,
      pnlPercent:
        summary.invested > 0 ? (summary.pnl / summary.invested) * 100 : null,
      xirr: summary.xirr,
      xirrReliable: summary.xirrReliable,
      unknownAccounts: summary.pnlUnknownAccounts,
    };
  }

  // Долг: пик из истории, текущий из активов
  const debtHistory = collectDebtObservations(
    doc.debtBalanceHistory ?? [],
    doc.brokerSnapshots,
    wealth.totalDebt,
    currentMonth,
    asOf.toISOString(),
  );
  const peakDebt = debtHistory.reduce(
    (max, obs) => Math.max(max, obs.totalDebt),
    0,
  );
  const debt =
    peakDebt > 0 || wealth.totalDebt > 0
      ? {
          current: wealth.totalDebt,
          peak: peakDebt,
          reduced: Math.max(0, peakDebt - wealth.totalDebt),
          paidOff: wealth.totalDebt <= 0 && peakDebt > 0,
        }
      : null;

  // Вехи
  const accountMilestones = buildAccountMilestones(doc.brokerAccounts);
  const depositMilestones = buildDepositMilestones(doc.brokerSnapshots);
  const capitalMilestones = buildCapitalMilestones(snapshots);
  const planMilestones = buildPlanMilestones(doc.forecastPlans);
  const debtMilestones = debt ? buildDebtMilestones(debt) : [];

  const firstSnapshot = snapshots[0];
  const snapshotMilestones: InvestorMilestone[] = firstSnapshot
    ? [
        {
          id: "snapshot-first",
          date: firstSnapshot.calendarMonth,
          label: "Первая выписка",
          title: "Первая выписка в истории",
          description: `Отчёт за ${firstSnapshot.label} — капитал ${new Intl.NumberFormat(
            "ru-RU",
            { maximumFractionDigits: 0 },
          ).format(firstSnapshot.grandTotal)} ₽.`,
          kind: "snapshot",
          amount: firstSnapshot.grandTotal,
        },
      ]
    : [];

  const milestones = sortByDate([
    ...accountMilestones,
    ...snapshotMilestones,
    ...depositMilestones,
    ...capitalMilestones,
    ...planMilestones,
    ...debtMilestones,
  ]);

  // Прогресс к целям
  const planProgress = resolvePlanProgress(
    doc.forecastPlans,
    currentGrandTotal,
    currentMonth,
  );

  // Следующие шаги
  const nextSteps: string[] = [];
  if (!hasBrokerData) {
    nextSteps.push(
      "Загрузите первый отчёт брокера на вкладке «Инвестиции», чтобы запустить историю.",
    );
  } else if (snapshots.length < 2) {
    nextSteps.push(
      "Загрузите ещё один отчёт — появятся динамика капитала и доходность.",
    );
  }
  if (returns && !returns.xirrReliable && returns.unknownAccounts === 0) {
    nextSteps.push(
      "История короткая — годовая доходность станет точнее с новыми выписками.",
    );
  }
  if (returns && returns.xirr == null && returns.invested === 0) {
    nextSteps.push(
      "В отчётах не найдены пополнения — XIRR и P&L появятся, когда будет известен вклад.",
    );
  }
  if (doc.forecastPlans.length === 0) {
    nextSteps.push(
      "Сохраните сценарий на вкладке «Инвестиции → Сложный процент», чтобы видеть прогресс к цели.",
    );
  }
  if (debt && debt.reduced > 0) {
    nextSteps.push(
      "Продолжайте гасить долг — освободившиеся платежи можно направить в капитал.",
    );
  }

  return {
    snapshots,
    capital,
    returns,
    debt,
    milestones,
    planProgress,
    nextSteps,
    hasBrokerData,
    hasSnapshots,
  };
}
