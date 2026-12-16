import {
  buildDebtStructure,
  buildDebtHistoryPoints,
  computeDebtLoad,
  computeLiquidBreakdown,
  computeResiliencePortfolio,
  computeResilienceVerdict,
  computeShockScenarios,
  HIGH_INTEREST_RATE_THRESHOLD,
  mergePortfolioIntoResilienceInput,
} from "@/lib/resilience-portfolio";
import { DEFAULT_RESILIENCE_INPUT } from "@/lib/resilience-defaults";
import {
  DEFAULT_DOCUMENT,
  type CustomAssets,
  type PortfolioDocument,
} from "@/lib/portfolio-types";

function assets(overrides: Partial<CustomAssets> = {}): CustomAssets {
  return { items: [], otherDebts: [], ...overrides };
}

function docWith(overrides: Partial<PortfolioDocument> = {}): PortfolioDocument {
  return { ...DEFAULT_DOCUMENT, ...overrides };
}

describe("computeLiquidBreakdown", () => {
  it("sums broker cash and active deposits", () => {
    const breakdown = computeLiquidBreakdown({
      brokerCashRub: 120_000,
      customAssets: assets({
        items: [
          {
            id: "d1",
            enabled: true,
            label: "Вклад",
            assetKind: "deposit",
            value: 300_000,
            debt: 0,
            monthlyDebtPayment: 0,
            debtAnnualRate: 0,
            growsWithInflation: false,
            returnMode: "percent",
            annualReturnPercent: 20,
            incomeAmount: 0,
            incomePeriod: "monthly",
            generatesDividendTax: false,
            notes: "",
          },
          {
            id: "a1",
            enabled: true,
            label: "Квартира",
            value: 5_000_000,
            debt: 1_000_000,
            monthlyDebtPayment: 20_000,
            debtAnnualRate: 10,
            growsWithInflation: true,
            returnMode: "none",
            annualReturnPercent: 0,
            incomeAmount: 0,
            incomePeriod: "monthly",
            generatesDividendTax: false,
            notes: "",
          },
        ],
      }),
    });

    expect(breakdown.brokerCash).toBe(120_000);
    expect(breakdown.depositLiquidity).toBe(300_000);
    expect(breakdown.total).toBe(420_000);
  });
});

describe("buildDebtStructure", () => {
  it("combines asset debt and other debt with weighted rate", () => {
    const structure = buildDebtStructure(
      assets({
        items: [
          {
            id: "apt",
            enabled: true,
            label: "Квартира",
            value: 5_000_000,
            debt: 2_000_000,
            monthlyDebtPayment: 30_000,
            debtAnnualRate: 10,
            growsWithInflation: true,
            returnMode: "none",
            annualReturnPercent: 0,
            incomeAmount: 0,
            incomePeriod: "monthly",
            generatesDividendTax: false,
            notes: "",
          },
        ],
        otherDebts: [
          {
            id: "card",
            enabled: true,
            label: "Кредитная карта",
            balance: 100_000,
            monthlyPayment: 8_000,
            annualInterestRate: 29,
          },
        ],
      }),
    );

    expect(structure.items).toHaveLength(2);
    expect(structure.totalBalance).toBe(2_100_000);
    expect(structure.monthlyPayment).toBe(38_000);
    // (2_000_000*10 + 100_000*29) / 2_100_000
    expect(structure.weightedAnnualRate).toBeCloseTo(
      (2_000_000 * 10 + 100_000 * 29) / 2_100_000,
      5,
    );
    expect(structure.highInterestBalance).toBe(100_000);
  });

  it("flags high-interest debt by threshold", () => {
    expect(HIGH_INTEREST_RATE_THRESHOLD).toBe(15);
  });
});

describe("computeDebtLoad", () => {
  it("returns unknown when income is missing", () => {
    const load = computeDebtLoad(30_000, 0);
    expect(load.verdict).toBe("unknown");
    expect(load.ratio).toBeNull();
  });

  it("classifies low / moderate / high load", () => {
    expect(computeDebtLoad(10_000, 100_000).verdict).toBe("low");
    expect(computeDebtLoad(30_000, 100_000).verdict).toBe("moderate");
    expect(computeDebtLoad(50_000, 100_000).verdict).toBe("high");
  });
});

describe("computeShockScenarios", () => {
  it("reports coverage of income loss", () => {
    const scenarios = computeShockScenarios({
      liquidReserves: 600_000,
      mandatoryMonthlyExpenses: 100_000,
      monthlyDebtService: 20_000,
      debtBalance: 1_000_000,
      weightedAnnualRate: 10,
      monthlyIncome: 200_000,
    });
    const incomeLoss = scenarios.find((s) => s.id === "income-loss");
    expect(incomeLoss?.verdict).toBe("ok"); // 6 мес.
    const withDebt = scenarios.find((s) => s.id === "income-loss-with-debt");
    expect(withDebt?.verdict).toBe("warn"); // 5 мес.
    const rateHike = scenarios.find((s) => s.id === "rate-hike");
    expect(rateHike).toBeDefined();
    expect(rateHike?.label).toContain("3%");
    expect(rateHike?.summary).toContain("вырастут");
  });

  it("marks thin reserves as critical", () => {
    const scenarios = computeShockScenarios({
      liquidReserves: 100_000,
      mandatoryMonthlyExpenses: 100_000,
      monthlyDebtService: 0,
      debtBalance: 0,
      weightedAnnualRate: 0,
      monthlyIncome: 200_000,
    });
    const incomeLoss = scenarios.find((s) => s.id === "income-loss");
    expect(incomeLoss?.verdict).toBe("critical");
    // Нет долга → сценарий «рост ставок» не генерируется
    expect(scenarios.some((s) => s.id === "rate-hike")).toBe(false);
  });
});

describe("computeResiliencePortfolio and verdict", () => {
  it("derives reserves, debt, net worth and income from a document", () => {
    const doc = docWith({
      brokerReport: {
        periodStart: "01.10.2026",
        periodEnd: "13.10.2026",
        createdAt: "13.10.2026",
        investor: "ИНВЕСТОР",
        contract: "S259RFF",
        assetsStart: 0,
        assetsEnd: 150_000,
        assetsChange: 150_000,
        securitiesStart: 0,
        securitiesEnd: 0,
        cashStart: 0,
        cashEnd: 150_000,
        securities: [],
        cash: [
          {
            platform: "Основной рынок",
            currency: "RUB",
            rateEnd: 1,
            start: 0,
            end: 150_000,
            change: 150_000,
          },
        ],
        trades: [],
        cashFlows: [],
      },
      customAssets: assets({
        otherDebts: [
          {
            id: "loan",
            enabled: true,
            label: "Потребкредит",
            balance: 200_000,
            monthlyPayment: 15_000,
            annualInterestRate: 18,
          },
        ],
      }),
      taxProfile: { annualIncome: 1_800_000 },
    });

    const snapshot = computeResiliencePortfolio(doc, new Date("2026-12-16T00:00:00Z"));

    expect(snapshot.liquid.total).toBe(150_000);
    expect(snapshot.debt.totalBalance).toBe(200_000);
    expect(snapshot.debt.monthlyPayment).toBe(15_000);
    expect(snapshot.monthlyIncome).toBeCloseTo(150_000, 0);
    expect(snapshot.debtLoad.verdict).toBe("low");
    expect(snapshot.hasBrokerData).toBe(true);
    expect(snapshot.hasDebt).toBe(true);

    const verdict = computeResilienceVerdict(snapshot, 50_000);
    expect(verdict.level).toBe("ok"); // 3 мес.
  });

  it("builds a debt history that ends with the current balance", () => {
    const points = buildDebtHistoryPoints(
      [{ id: "h1", recordedAt: "2026-10-01T00:00:00Z", totalDebt: 400_000, source: "assets" }],
      [],
      300_000,
      new Date("2026-12-16T00:00:00Z"),
    );
    expect(points.length).toBeGreaterThanOrEqual(2);
    expect(points[points.length - 1].totalDebt).toBe(300_000);
  });
});

describe("mergePortfolioIntoResilienceInput", () => {
  it("auto-fills only untouched default fields", () => {
    const doc = docWith({
      brokerReport: {
        periodStart: "01.10.2026",
        periodEnd: "13.10.2026",
        createdAt: "13.10.2026",
        investor: "ИНВЕСТОР",
        contract: "S259RFF",
        assetsStart: 0,
        assetsEnd: 250_000,
        assetsChange: 250_000,
        securitiesStart: 0,
        securitiesEnd: 0,
        cashStart: 0,
        cashEnd: 250_000,
        securities: [],
        cash: [
          {
            platform: "Основной рынок",
            currency: "RUB",
            rateEnd: 1,
            start: 0,
            end: 250_000,
            change: 250_000,
          },
        ],
        trades: [],
        cashFlows: [],
      },
      customAssets: assets({
        otherDebts: [
          {
            id: "loan",
            enabled: true,
            label: "Потребкредит",
            balance: 120_000,
            monthlyPayment: 9_000,
            annualInterestRate: 12,
          },
        ],
      }),
    });

    const merged = mergePortfolioIntoResilienceInput(
      DEFAULT_RESILIENCE_INPUT,
      doc,
    );
    expect(merged.liquidAssets).toBe(250_000);
    expect(merged.debt.totalBalance).toBe(120_000);
    expect(merged.debt.monthlyPayments).toBe(9_000);

    // Ручная правка долга не перезаписывается
    const custom = {
      ...DEFAULT_RESILIENCE_INPUT,
      debt: { ...DEFAULT_RESILIENCE_INPUT.debt, totalBalance: 77_000 },
    };
    const preserved = mergePortfolioIntoResilienceInput(custom, doc);
    expect(preserved.debt.totalBalance).toBe(77_000);
  });

  it("leaves input untouched when portfolio has no data", () => {
    const doc = docWith();
    const merged = mergePortfolioIntoResilienceInput(
      DEFAULT_RESILIENCE_INPUT,
      doc,
    );
    expect(merged).toEqual(DEFAULT_RESILIENCE_INPUT);
  });
});
