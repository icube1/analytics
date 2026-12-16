/**
 * «Финансовый щит» на реальных данных портфеля.
 *
 * Берёт ликвидность (деньги брокера + активные вклады), структуру и историю
 * долга, долговую нагрузку (платежи / доход) и детерминированные сценарии
 * шока. Чистые функции без I/O — тестируются в __tests__/resilience-portfolio.test.ts.
 *
 * Профиль домохозяйства и обязательные расходы остаются вручную вводимыми
 * (их нельзя вывести из портфеля) и живут в lib/resilience-plan.ts.
 */
import { formatCalendarMonthLabel } from "./broker-deposits";
import {
  getCustomAssetsMonthlyIncome,
  getEnabledItems,
} from "./custom-assets";
import { getEnabledDebts } from "./debt-amortization";
import { collectDebtObservations } from "./debt-history";
import { DEFAULT_RESILIENCE_INPUT } from "./resilience-defaults";
import type { ResilienceInput } from "./resilience-plan";
import { getTotalWealth } from "./portfolio-wealth";
import { isDepositActive, isDepositItem } from "./term-deposits";
import type {
  BrokerBalanceSnapshot,
  CustomAssets,
  DebtBalanceEntry,
  PortfolioDocument,
} from "./portfolio-types";

/** Порог «дорогого» долга, % годовых */
export const HIGH_INTEREST_RATE_THRESHOLD = 15;

export interface DebtStructureItem {
  id: string;
  label: string;
  balance: number;
  monthlyPayment: number;
  annualRate: number;
  kind: "asset" | "other";
}

export interface DebtStructure {
  items: DebtStructureItem[];
  totalBalance: number;
  monthlyPayment: number;
  /** Средневзвешенная по остатку ставка, % годовых */
  weightedAnnualRate: number;
  /** Остаток по долгам со ставкой выше порога */
  highInterestBalance: number;
}

export interface LiquidBreakdown {
  brokerCash: number;
  depositLiquidity: number;
  total: number;
}

export interface DebtHistoryPoint {
  recordedAt: string;
  calendarMonth: string;
  label: string;
  totalDebt: number;
}

export interface DebtLoad {
  monthlyIncome: number;
  monthlyDebtService: number;
  /** Платежи / доход, 0–1; null — доход не известен */
  ratio: number | null;
  verdict: "low" | "moderate" | "high" | "unknown";
  label: string;
  recommendation: string;
}

export interface ShockScenario {
  id: string;
  label: string;
  verdict: "ok" | "warn" | "critical";
  summary: string;
}

export interface ResiliencePortfolioSnapshot {
  liquid: LiquidBreakdown;
  debt: DebtStructure;
  debtHistory: DebtHistoryPoint[];
  monthlyIncome: number;
  debtLoad: DebtLoad;
  /** Чистый капитал: брокер + активы (gross) − весь долг */
  netWorth: number;
  /** Стоимость активов (брокер + пользовательские) без вычета долга */
  totalAssets: number;
  /** Погашено тела долга с первого наблюдения */
  debtPaid: number;
  hasBrokerData: boolean;
  hasDebt: boolean;
  hasReserves: boolean;
  hasIncomeData: boolean;
}

const RUB0 = new Intl.NumberFormat("ru-RU", { maximumFractionDigits: 0 });

export function formatRub0(amount: number): string {
  if (!Number.isFinite(amount)) return "—";
  return `${RUB0.format(amount)} ₽`;
}

/** Ликвидная подушка: деньги брокера + активные срочные вклады. */
export function computeLiquidBreakdown(args: {
  brokerCashRub: number;
  customAssets: CustomAssets;
}): LiquidBreakdown {
  let depositLiquidity = 0;
  for (const item of getEnabledItems(args.customAssets)) {
    if (!isDepositItem(item)) continue;
    if (!isDepositActive(item)) continue;
    depositLiquidity += item.value;
  }
  const brokerCash = Math.max(0, args.brokerCashRub);
  return {
    brokerCash,
    depositLiquidity,
    total: brokerCash + depositLiquidity,
  };
}

export function buildDebtStructure(customAssets: CustomAssets): DebtStructure {
  const items: DebtStructureItem[] = [];

  for (const item of getEnabledItems(customAssets)) {
    if (item.debt <= 0 && item.monthlyDebtPayment <= 0) continue;
    items.push({
      id: `asset-${item.id}`,
      label: item.label,
      balance: item.debt,
      monthlyPayment: item.monthlyDebtPayment,
      annualRate: item.debtAnnualRate,
      kind: "asset",
    });
  }

  for (const debt of getEnabledDebts(customAssets)) {
    items.push({
      id: debt.id,
      label: debt.label,
      balance: debt.balance,
      monthlyPayment: debt.monthlyPayment,
      annualRate: debt.annualInterestRate,
      kind: "other",
    });
  }

  const totalBalance = items.reduce((sum, item) => sum + item.balance, 0);
  const monthlyPayment = items.reduce(
    (sum, item) => sum + item.monthlyPayment,
    0,
  );
  const weightedAnnualRate =
    totalBalance > 0
      ? items.reduce(
          (sum, item) => sum + item.balance * item.annualRate,
          0,
        ) / totalBalance
      : 0;
  const highInterestBalance = items
    .filter((item) => item.annualRate >= HIGH_INTEREST_RATE_THRESHOLD)
    .reduce((sum, item) => sum + item.balance, 0);

  return {
    items,
    totalBalance,
    monthlyPayment,
    weightedAnnualRate,
    highInterestBalance,
  };
}

export function buildDebtHistoryPoints(
  history: DebtBalanceEntry[],
  snapshots: BrokerBalanceSnapshot[],
  currentDebt: number,
  asOf: Date = new Date(),
): DebtHistoryPoint[] {
  const currentMonth = `${asOf.getFullYear()}-${String(
    asOf.getMonth() + 1,
  ).padStart(2, "0")}`;
  const observations = collectDebtObservations(
    history,
    snapshots,
    currentDebt,
    currentMonth,
    asOf.toISOString(),
  );
  return observations.map((obs) => ({
    recordedAt: obs.recordedAt,
    calendarMonth: obs.calendarMonth,
    label: formatCalendarMonthLabel(obs.calendarMonth),
    totalDebt: obs.totalDebt,
  }));
}

/** Ежемесячный доход: годовой доход из налогового профиля + пассивный доход активов. */
export function resolveMonthlyIncome(doc: PortfolioDocument): number {
  const annualIncome = doc.taxProfile?.annualIncome ?? 0;
  const passiveMonthly = getCustomAssetsMonthlyIncome(doc.customAssets);
  return annualIncome / 12 + passiveMonthly;
}

export function computeDebtLoad(
  monthlyDebtService: number,
  monthlyIncome: number,
): DebtLoad {
  if (monthlyIncome <= 0) {
    return {
      monthlyIncome,
      monthlyDebtService,
      ratio: null,
      verdict: "unknown",
      label: "Доход не указан",
      recommendation:
        "Укажите годовой доход в «Счета и налоги», чтобы оценить долговую нагрузку.",
    };
  }

  const ratio = monthlyDebtService / monthlyIncome;
  if (ratio < 0.2) {
    return {
      monthlyIncome,
      monthlyDebtService,
      ratio,
      verdict: "low",
      label: "Комфортная",
      recommendation:
        "Платежи по долгу занимают меньше 20% дохода — запас на сбережения сохраняется.",
    };
  }
  if (ratio < 0.4) {
    return {
      monthlyIncome,
      monthlyDebtService,
      ratio,
      verdict: "moderate",
      label: "Заметная",
      recommendation:
        "Долговая нагрузка заметная: держите резерв толще и не наращивайте обязательные платежи.",
    };
  }
  return {
    monthlyIncome,
    monthlyDebtService,
    ratio,
    verdict: "high",
    label: "Высокая",
    recommendation:
      "Платежи по долгу превышают 40% дохода — приоритет на снижение нагрузки или рефинансирование.",
  };
}

function monthsCovered(reserves: number, monthlyBurn: number): number {
  if (monthlyBurn <= 0) return Number.POSITIVE_INFINITY;
  return reserves / monthlyBurn;
}

export function computeShockScenarios(args: {
  liquidReserves: number;
  mandatoryMonthlyExpenses: number;
  monthlyDebtService: number;
  debtBalance: number;
  weightedAnnualRate: number;
  monthlyIncome: number;
}): ShockScenario[] {
  const mandatory = Math.max(args.mandatoryMonthlyExpenses, 0);
  const reserves = Math.max(args.liquidReserves, 0);
  const debtService = Math.max(args.monthlyDebtService, 0);
  const scenarios: ShockScenario[] = [];

  const incomeLoss = monthsCovered(reserves, mandatory);
  scenarios.push({
    id: "income-loss",
    label: "Потеря дохода",
    verdict:
      incomeLoss >= 6 ? "ok" : incomeLoss >= 3 ? "warn" : "critical",
    summary:
      incomeLoss === Number.POSITIVE_INFINITY
        ? "Обязательные расходы не заданы — укажите их, чтобы оценить запас прочности."
        : `Ликвидности хватит на ${incomeLoss.toFixed(1)} мес. обязательных расходов (цель — от 3 до 6 мес.).`,
  });

  const withDebtBurn = mandatory + debtService;
  const incomeLossWithDebt = monthsCovered(reserves, withDebtBurn);
  scenarios.push({
    id: "income-loss-with-debt",
    label: "Потеря дохода + долг",
    verdict:
      incomeLossWithDebt >= 6
        ? "ok"
        : incomeLossWithDebt >= 3
          ? "warn"
          : "critical",
    summary:
      debtService <= 0
        ? "Долговых платежей нет — сценарий совпадает с потерей дохода."
        : `С учётом долговых платежей (${formatRub0(
            debtService,
          )}/мес.) резерва хватит на ${incomeLossWithDebt.toFixed(
            1,
          )} мес.`,
  });

  if (args.debtBalance > 0) {
    const extraAnnualInterest = args.debtBalance * 0.03;
    const extraMonthly = extraAnnualInterest / 12;
    const income = Math.max(args.monthlyIncome, 0);
    const verdict =
      income <= 0
        ? "warn"
        : extraMonthly / income >= 0.05
          ? "critical"
          : extraMonthly / income >= 0.02
            ? "warn"
            : "ok";
    scenarios.push({
      id: "rate-hike",
      label: "Ставки выше на 3 п.п.",
      verdict,
      summary: `При рефинансировании под ставку +3 п.п. проценты вырастут примерно на ${formatRub0(
        extraMonthly,
      )}/мес. (сейчас средневзвешенная ставка ${args.weightedAnnualRate.toFixed(
        1,
      )}%).`,
    });
  }

  const shock = Math.max(mandatory, 50_000);
  const remainingAfterShock = reserves - shock;
  scenarios.push({
    id: "unexpected-expense",
    label: "Непредвиденный расход",
    verdict:
      remainingAfterShock >= mandatory
        ? "ok"
        : remainingAfterShock >= mandatory * 0.5
          ? "warn"
          : "critical",
    summary: `Разовый расход ~${formatRub0(
      shock,
    )} оставит ${formatRub0(
      Math.max(remainingAfterShock, 0),
    )} ликвидности — это ${formatRub0(
      mandatory,
    )}/мес. обязательных трат.`,
  });

  return scenarios;
}

export function computeResiliencePortfolio(
  doc: PortfolioDocument,
  asOf: Date = new Date(),
): ResiliencePortfolioSnapshot {
  const wealth = getTotalWealth(doc.brokerReport, doc.customAssets);
  const liquid = computeLiquidBreakdown({
    brokerCashRub: wealth.brokerCashRub,
    customAssets: doc.customAssets,
  });
  const debt = buildDebtStructure(doc.customAssets);
  const otherDebtBalance = getEnabledDebts(doc.customAssets).reduce(
    (sum, item) => sum + item.balance,
    0,
  );
  const debtHistory = buildDebtHistoryPoints(
    doc.debtBalanceHistory ?? [],
    doc.brokerSnapshots,
    debt.totalBalance,
    asOf,
  );

  const monthlyIncome = resolveMonthlyIncome(doc);
  const debtLoad = computeDebtLoad(debt.monthlyPayment, monthlyIncome);

  const firstDebt =
    debtHistory.length > 0 ? debtHistory[0].totalDebt : debt.totalBalance;
  const debtPaid = Math.max(0, firstDebt - debt.totalBalance);

  const hasBrokerData =
    wealth.brokerTotal > 0 || doc.brokerAccounts.length > 0;

  return {
    liquid,
    debt,
    debtHistory,
    monthlyIncome,
    debtLoad,
    netWorth: wealth.grandTotal - otherDebtBalance,
    totalAssets: wealth.grandTotal,
    debtPaid,
    hasBrokerData,
    hasDebt: debt.totalBalance > 0 || debt.monthlyPayment > 0,
    hasReserves: liquid.total > 0,
    hasIncomeData: monthlyIncome > 0,
  };
}

export interface ResilienceVerdict {
  level: "strong" | "ok" | "thin" | "critical";
  title: string;
  summary: string;
  recommendations: string[];
}

/** Сводный вердикт по подушке безопасности. */
export function computeResilienceVerdict(
  snapshot: ResiliencePortfolioSnapshot,
  mandatoryMonthlyExpenses: number,
): ResilienceVerdict {
  const recommendations: string[] = [];
  const mandatory = Math.max(mandatoryMonthlyExpenses, 0);

  if (mandatory > 0) {
    const months = snapshot.liquid.total / mandatory;
    if (months < 3) {
      recommendations.push(
        `Доведите ликвидный резерв до 3 мес. обязательных расходов (сейчас ${months.toFixed(
          1,
        )} мес.).`,
      );
    } else if (months < 6) {
      recommendations.push(
        `Резерв покрывает ${months.toFixed(
          1,
        )} мес. — хороший уровень, целевой ориентир 6 мес. при нестабильном доходе.`,
      );
    }
  }

  if (snapshot.debt.highInterestBalance > 0) {
    recommendations.push(
      `Есть дорогой долг (${formatRub0(
        snapshot.debt.highInterestBalance,
      )} под ставку ≥ ${HIGH_INTEREST_RATE_THRESHOLD}%) — его стоит гасить в приоритете.`,
    );
  }

  if (snapshot.debtLoad.verdict === "high") {
    recommendations.push(snapshot.debtLoad.recommendation);
  }

  if (!snapshot.hasReserves && !snapshot.hasBrokerData) {
    recommendations.push(
      "Добавьте отчёт брокера или вклад в «Другие активы» — без данных подушку не посчитать.",
    );
  }

  let level: ResilienceVerdict["level"];
  let title: string;
  let summary: string;

  if (!snapshot.hasReserves && !snapshot.hasDebt && !snapshot.hasBrokerData) {
    level = "critical";
    title = "Нет данных";
    summary = "Портфель пуст — сначала загрузите отчёт брокера и добавьте активы.";
  } else if (mandatory > 0) {
    const months = snapshot.liquid.total / mandatory;
    if (months >= 6) {
      level = "strong";
      title = "Подушка крепкая";
      summary = `Ликвидность покрывает ${months.toFixed(1)} мес. обязательных расходов.`;
    } else if (months >= 3) {
      level = "ok";
      title = "Подушка достаточная";
      summary = `Ликвидность покрывает ${months.toFixed(1)} мес. обязательных расходов.`;
    } else if (months > 0) {
      level = "thin";
      title = "Подушка тонкая";
      summary = `Ликвидности хватит на ${months.toFixed(1)} мес. — меньше 3-месячного минимума.`;
    } else {
      level = "critical";
      title = "Подушки нет";
      summary = "Ликвидный резерв нулевой — любой сбой дохода сразу бьёт по бюджету.";
    }
  } else {
    level = "ok";
    title = "Данные собраны";
    summary =
      "Укажите обязательные расходы, чтобы получить оценку покрытия в месяцах.";
  }

  return { level, title, summary, recommendations };
}

/**
 * Подставляет ликвидность и долг из портфеля в ручной ввод, если пользователь
 * ещё не менял эти поля (они равны значениям по умолчанию). Свои правки
 * сохраняются.
 */
export function mergePortfolioIntoResilienceInput(
  input: ResilienceInput,
  doc: PortfolioDocument,
): ResilienceInput {
  const wealth = getTotalWealth(doc.brokerReport, doc.customAssets);
  const liquid = computeLiquidBreakdown({
    brokerCashRub: wealth.brokerCashRub,
    customAssets: doc.customAssets,
  });
  const debt = buildDebtStructure(doc.customAssets);

  const hasPortfolioData =
    liquid.total > 0 || debt.totalBalance > 0 || debt.monthlyPayment > 0;
  if (!hasPortfolioData) return input;

  const defaults = DEFAULT_RESILIENCE_INPUT;
  return {
    ...input,
    liquidAssets:
      input.liquidAssets === defaults.liquidAssets
        ? liquid.total
        : input.liquidAssets,
    debt: {
      ...input.debt,
      totalBalance:
        input.debt.totalBalance === defaults.debt.totalBalance
          ? debt.totalBalance
          : input.debt.totalBalance,
      monthlyPayments:
        input.debt.monthlyPayments === defaults.debt.monthlyPayments
          ? debt.monthlyPayment
          : input.debt.monthlyPayments,
      weightedAnnualRate:
        input.debt.weightedAnnualRate === defaults.debt.weightedAnnualRate
          ? debt.weightedAnnualRate
          : input.debt.weightedAnnualRate,
      highInterestBalance:
        input.debt.highInterestBalance === defaults.debt.highInterestBalance
          ? debt.highInterestBalance
          : input.debt.highInterestBalance,
    },
  };
}
