import {
  buildInvestorJourney,
  CAPITAL_MILESTONE_THRESHOLDS,
} from "@/lib/investor-journey";
import {
  DEFAULT_DOCUMENT,
  type BrokerBalanceSnapshot,
  type PortfolioDocument,
  type SavedForecastPlan,
} from "@/lib/portfolio-types";

function snapshot(overrides: Partial<BrokerBalanceSnapshot> = {}): BrokerBalanceSnapshot {
  return {
    id: "snap-1",
    uploadedAt: "2026-10-13T10:00:00.000Z",
    fileName: "S259RFF.html",
    periodStart: "01.10.2026",
    periodEnd: "13.10.2026",
    brokerTotal: 400_000,
    cashRub: 1_000,
    securities: [],
    customAssetsTotal: 0,
    totalDebt: 0,
    grandTotal: 400_000,
    deposits: [],
    ...overrides,
  };
}

function docWith(overrides: Partial<PortfolioDocument> = {}): PortfolioDocument {
  return { ...DEFAULT_DOCUMENT, ...overrides };
}

describe("buildInvestorJourney", () => {
  it("returns a helpful empty state without broker data", () => {
    const journey = buildInvestorJourney(
      docWith(),
      new Date("2026-12-16T00:00:00Z"),
    );
    expect(journey.hasBrokerData).toBe(false);
    expect(journey.hasSnapshots).toBe(false);
    expect(journey.capital).toBeNull();
    expect(journey.nextSteps.some((s) => /отчёт брокера/i.test(s))).toBe(true);
  });

  it("builds capital history, milestones and next steps from snapshots", () => {
    const snapshots: BrokerBalanceSnapshot[] = [
      snapshot({
        id: "s1",
        uploadedAt: "2026-09-15T10:00:00.000Z",
        periodEnd: "15.09.2026",
        brokerTotal: 100_000,
        grandTotal: 100_000,
      }),
      snapshot({
        id: "s2",
        uploadedAt: "2026-11-15T10:00:00.000Z",
        periodEnd: "15.11.2026",
        brokerTotal: 300_000,
        grandTotal: 300_000,
      }),
    ];

    const journey = buildInvestorJourney(
      docWith({ brokerSnapshots: snapshots }),
      new Date("2026-12-16T00:00:00Z"),
    );

    expect(journey.hasSnapshots).toBe(true);
    expect(journey.snapshots).toHaveLength(2);
    expect(journey.capital?.firstTotal).toBe(100_000);
    expect(journey.capital?.currentTotal).toBe(300_000);
    expect(journey.capital?.growth).toBe(200_000);

    const kinds = journey.milestones.map((m) => m.kind);
    expect(kinds).toContain("snapshot");
    expect(kinds).toContain("capital");
    expect(
      journey.milestones.some((m) => m.id === "capital-100000"),
    ).toBe(true);
  });

  it("reports deposit and capital-threshold milestones", () => {
    const snapshots: BrokerBalanceSnapshot[] = [
      snapshot({
        id: "s1",
        uploadedAt: "2026-10-13T10:00:00.000Z",
        periodEnd: "13.10.2026",
        brokerTotal: 60_000,
        grandTotal: 60_000,
        deposits: [
          {
            id: "dep-1",
            date: "02.10.2026",
            amount: 50_000,
            description: "Пополнение счёта",
          },
        ],
      }),
    ];

    const journey = buildInvestorJourney(
      docWith({ brokerSnapshots: snapshots }),
      new Date("2026-12-16T00:00:00Z"),
    );

    expect(journey.milestones.some((m) => m.id === "deposit-first")).toBe(true);
    expect(journey.milestones.some((m) => m.id === "capital-50000")).toBe(true);
  });

  it("computes progress towards saved forecast plans", () => {
    const plan: SavedForecastPlan = {
      id: "plan-1",
      name: "Цель 1 млн",
      savedAt: "2026-10-01T00:00:00Z",
      params: DEFAULT_DOCUMENT.compoundParams,
      brokerTotal: 400_000,
      customAssets: DEFAULT_DOCUMENT.customAssets,
      points: [
        {
          month: 12,
          calendarMonth: "2027-09",
          label: "12",
          balance: 1_000_000,
          realBalance: 900_000,
          monthlyTotalContribution: 50_000,
          monthlyBrokerInvest: 50_000,
          monthlyDebtPayment: 0,
          totalDebt: 0,
        },
      ],
      summary: {
        finalBalance: 1_000_000,
        finalRealBalance: 900_000,
        totalContributed: 600_000,
        effectiveAnnualReturn: 12,
        finalTotalDebt: 0,
      },
    };

    const journey = buildInvestorJourney(
      docWith({
        brokerSnapshots: [
          snapshot({ brokerTotal: 200_000, grandTotal: 200_000 }),
        ],
        forecastPlans: [plan],
      }),
      new Date("2026-12-16T00:00:00Z"),
    );

    expect(journey.planProgress).toHaveLength(1);
    expect(journey.planProgress[0].name).toBe("Цель 1 млн");
    expect(journey.planProgress[0].targetBalance).toBe(1_000_000);
    // 200_000 / 1_000_000
    expect(journey.planProgress[0].progressPercent).toBeCloseTo(20, 5);
    expect(journey.milestones.some((m) => m.kind === "plan")).toBe(true);
  });

  it("ships ascending capital thresholds", () => {
    expect(CAPITAL_MILESTONE_THRESHOLDS[0]).toBe(50_000);
    expect(CAPITAL_MILESTONE_THRESHOLDS).toContain(1_000_000);
    const sorted = [...CAPITAL_MILESTONE_THRESHOLDS].sort((a, b) => a - b);
    expect(sorted).toEqual([...CAPITAL_MILESTONE_THRESHOLDS]);
  });
});
