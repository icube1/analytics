import {
  COMBINED_SCALE_SINCE,
  carryForwardLosses,
  iisClosureTax,
  iisContributionDeduction,
  iisMinimumHoldingYears,
  investmentTaxRegime,
  ndflBroker,
  ndflInvestment,
  netBrokerResult,
} from "@/lib/tax";

describe("ndflBroker", () => {
  it("charges 13% up to 2,4 млн ₽", () => {
    expect(ndflBroker(1_000_000).total).toBeCloseTo(130_000, 2);
    expect(ndflBroker(2_400_000).total).toBeCloseTo(312_000, 2);
  });

  it("charges 15% above the threshold and keeps the first band flat", () => {
    const result = ndflBroker(3_400_000);
    expect(result.total).toBeCloseTo(462_000, 2);
    expect(result.bands).toHaveLength(2);
    expect(result.bands[1].rate).toBe(0.15);
    expect(result.bands[1].base).toBeCloseTo(1_000_000, 2);
  });

  it("returns zero for a loss", () => {
    expect(ndflBroker(-75_203.11).total).toBe(0);
  });
});

describe("iisMinimumHoldingYears", () => {
  it("is 5 years for contracts opened in 2024–2026", () => {
    expect(iisMinimumHoldingYears(2024)).toBe(5);
    expect(iisMinimumHoldingYears(2026)).toBe(5);
  });

  it("grows by a year until 10", () => {
    expect(iisMinimumHoldingYears(2027)).toBe(6);
    expect(iisMinimumHoldingYears(2029)).toBe(8);
    expect(iisMinimumHoldingYears(2031)).toBe(10);
    expect(iisMinimumHoldingYears(2040)).toBe(10);
  });
});

describe("iisContributionDeduction", () => {
  it("returns 13% of 400 000 ₽ deposits", () => {
    const result = iisContributionDeduction({ deposits: 400_000, ndflRate: 0.13 });
    expect(result.eligible).toBe(400_000);
    expect(result.refund).toBeCloseTo(52_000, 2);
  });

  it("caps the base at the 400 000 ₽ limit", () => {
    const result = iisContributionDeduction({ deposits: 900_000, ndflRate: 0.15 });
    expect(result.eligible).toBe(400_000);
    expect(result.refund).toBeCloseTo(60_000, 2);
  });

  it("never exceeds the tax actually paid", () => {
    const result = iisContributionDeduction({
      deposits: 400_000,
      ndflRate: 0.13,
      paidNdfl: 30_000,
    });
    expect(result.refund).toBeCloseTo(30_000, 2);
    expect(result.limitedByPaidTax).toBe(true);
  });
});

describe("iisClosureTax", () => {
  it("applies the income deduction only after the minimum holding period", () => {
    const early = iisClosureTax({ finResult: 1_000_000, contractYear: 2025, heldYears: 2 });
    expect(early.deductionAvailable).toBe(false);
    expect(early.tax).toBeCloseTo(130_000, 2);

    const matured = iisClosureTax({ finResult: 1_000_000, contractYear: 2025, heldYears: 5 });
    expect(matured.deductionAvailable).toBe(true);
    expect(matured.taxFree).toBe(1_000_000);
    expect(matured.tax).toBe(0);
  });

  it("caps the tax-free part at 30 млн ₽", () => {
    const result = iisClosureTax({
      finResult: 35_000_000,
      contractYear: 2025,
      heldYears: 6,
    });
    expect(result.taxFree).toBe(30_000_000);
    expect(result.taxable).toBe(5_000_000);
    // 13% с 2,4 млн + 15% с 2,6 млн
    expect(result.tax).toBeCloseTo(312_000 + 390_000, 2);
  });
});

describe("carryForwardLosses", () => {
  it("uses the oldest loss first and keeps the remainder", () => {
    const result = carryForwardLosses([{ year: "2025", amount: 100_000 }], 60_000, 2026);
    expect(result.used).toBe(60_000);
    expect(result.taxableBase).toBe(0);
    expect(result.remaining).toHaveLength(1);
    expect(result.remaining[0].amount).toBe(40_000);
  });

  it("drops losses older than 10 years", () => {
    const result = carryForwardLosses([{ year: "2015", amount: 50_000 }], 100_000, 2026);
    expect(result.used).toBe(0);
    expect(result.expired).toHaveLength(1);
    expect(result.taxableBase).toBe(100_000);
  });
});

describe("netBrokerResult", () => {
  it("nets profit of one account against loss of another", () => {
    expect(netBrokerResult([120_000, -75_203.11])).toBeCloseTo(44_796.89, 2);
  });
});

describe("investmentTaxRegime (закон № 363-ФЗ)", () => {
  it("keeps the separate 13/15% scale through 2026 and switches in 2027", () => {
    expect(investmentTaxRegime(2026)).toBe("separate");
    expect(investmentTaxRegime(COMBINED_SCALE_SINCE)).toBe("combined");
    expect(investmentTaxRegime(2030)).toBe("combined");
  });
});

describe("ndflInvestment", () => {
  it("ignores salary for 2026 (income stays on its own 13/15% scale)", () => {
    const result = ndflInvestment({
      base: 3_400_000,
      otherIncome: 8_000_000,
      year: 2026,
    });
    expect(result.regime).toBe("separate");
    expect(result.total).toBeCloseTo(462_000, 2);
  });

  it("stacks the investment base on top of salary from 2027", () => {
    // зарплата 2,4 млн уже выбрала ступень 13%, поэтому 1 млн прибыли идёт по 15%
    const result = ndflInvestment({
      base: 1_000_000,
      otherIncome: 2_400_000,
      year: 2027,
    });
    expect(result.regime).toBe("combined");
    expect(result.total).toBeCloseTo(150_000, 2);
    expect(result.marginalRate).toBe(0.15);
    expect(result.effectiveRate).toBeCloseTo(0.15, 6);
  });

  it("reaches 18% where the separate scale stopped at 15%", () => {
    const combined = ndflInvestment({ base: 8_000_000, year: 2027 });
    // 312 000 + 390 000 + 3 млн × 18%
    expect(combined.total).toBeCloseTo(1_242_000, 2);
    expect(ndflBroker(8_000_000).total).toBeCloseTo(1_152_000, 2);
    expect(combined.marginalRate).toBe(0.18);
  });

  it("charges nothing on a loss", () => {
    expect(ndflInvestment({ base: -75_203.11, year: 2027 }).total).toBe(0);
  });
});

describe("iisClosureTax from 2027", () => {
  it("taxes the early-closure result on the combined scale", () => {
    const result = iisClosureTax({
      finResult: 1_000_000,
      contractYear: 2025,
      heldYears: 2,
      year: 2027,
      otherIncome: 2_400_000,
    });
    expect(result.regime).toBe("combined");
    expect(result.deductionAvailable).toBe(false);
    expect(result.tax).toBeCloseTo(150_000, 2);
  });

  it("still exempts the first 30 млн ₽ after the minimum term", () => {
    const result = iisClosureTax({
      finResult: 35_000_000,
      contractYear: 2025,
      heldYears: 6,
      year: 2027,
    });
    expect(result.taxFree).toBe(30_000_000);
    expect(result.taxable).toBe(5_000_000);
    expect(result.tax).toBeCloseTo(312_000 + 390_000, 2);
  });
});

describe("iisContributionDeduction with a known income", () => {
  it("computes the refund as the tax difference at a bracket boundary", () => {
    const result = iisContributionDeduction({
      deposits: 400_000,
      ndflRate: 0.15,
      annualIncome: 2_500_000,
    });
    // НДФЛ(2,5 млн) − НДФЛ(2,1 млн) = 327 000 − 273 000
    expect(result.refund).toBeCloseTo(54_000, 2);
  });
});
