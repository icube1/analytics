/**
 * Налоги РФ по брокерским счетам и ИИС.
 *
 * Правила 2026 (до реформы): доходы по ЦБ/ПФИ — отдельная база (п. 6 ст. 210),
 * ставка 13% до 2,4 млн ₽ и 15% свыше (п. 1.1 ст. 224).
 *
 * Правила с 01.01.2027 (Федеральный закон от 30.11.2026 № 363-ФЗ, бывший
 * законопроект № 617-9): п. 6 ст. 210 и п. 1.1 ст. 224 отменены, инвестиционный
 * доход попадает в п. 2.1 ст. 210 и облагается по общей пятиступенчатой шкале
 * 13 / 15 / 18 / 20 / 22%. Базы по-прежнему считаются отдельно (каждая со своими
 * расходами и льготами), но для ставки они складываются: облагаемый результат по
 * ЦБ встаёт «после» зарплаты. Поэтому налог с инвестиций =
 *   НДФЛ(прочие доходы + база по ЦБ) − НДФЛ(прочие доходы),
 * а не «база × одна ставка».
 *
 * Источники: НК РФ ст. 210 п. 2.1, ст. 214.1, ст. 214.9, ст. 219.2, ст. 220.1,
 * ст. 224 п. 1 (в ред. 363-ФЗ), ст. 225. Всё, что здесь считается — ОЦЕНКА для
 * интерфейса, а не налоговая декларация: точную сумму определяет налоговый
 * агент/ФНС (она же делает годовой перерасчёт по совокупности баз).
 *
 * Что не поменялось:
 *  • Убыток одного брокерского счёта сальдируется с прибылью другого у того же
 *    брокера, но НЕ с ИИС; между брокерами — только через 3-НДФЛ.
 *  • Убыток по обращающимся ЦБ переносится 10 лет (только через 3-НДФЛ).
 *    Шкала не разрешает вычитать биржевой убыток из зарплаты.
 *  • ИИС-3 даёт оба вычета: по взносам (лимит 400 000 ₽/год) и по доходу
 *    (до 30 млн ₽ при закрытии после минимального срока). Освобождённый доход
 *    в совокупность для шкалы не входит.
 */

/** Порог первой ступени шкалы (ст. 224 п. 1 НК РФ) */
export const NDFL_BASE_THRESHOLD = 2_400_000;
/** Ставки прежней отдельной шкалы по ЦБ (для доходов 2026 г. и ранее) */
export const NDFL_RATE_LOW = 0.13;
export const NDFL_RATE_HIGH = 0.15;

/** Первый налоговый год, доходы которого считаются по общей шкале (363-ФЗ) */
export const COMBINED_SCALE_SINCE = 2027;

/** Лимит взносов для вычета по ИИС-3 (ст. 219.2 п. 2 пп. 1) */
export const IIS_CONTRIBUTION_LIMIT = 400_000;
/** Максимальный вычет по доходу на ИИС-3 (ст. 219.2 п. 3) */
export const IIS_INCOME_CAP = 30_000_000;
/** Срок переноса убытка по обращающимся ЦБ (ст. 220.1) */
export const LOSS_CARRY_YEARS = 10;

/**
 * Общая пятиступенчатая шкала НДФЛ (ст. 224 п. 1 НК РФ в ред. 363-ФЗ).
 * С 2027 года к ней же приводятся инвестиционные доходы.
 */
export const NDFL_SCALE: readonly { upTo: number; rate: number }[] = [
  { upTo: 2_400_000, rate: 0.13 },
  { upTo: 5_000_000, rate: 0.15 },
  { upTo: 20_000_000, rate: 0.18 },
  { upTo: 50_000_000, rate: 0.2 },
  { upTo: Number.POSITIVE_INFINITY, rate: 0.22 },
];

export interface TaxBand {
  rate: number;
  base: number;
  tax: number;
}

export interface NdflResult {
  bands: TaxBand[];
  total: number;
}

/**
 * НДФЛ с отрезка (from; to] по общей шкале. Нарезка на ступени — чтобы
 * интерфейс мог показать, какая часть дохода попала в 13%, а какая в 18%.
 */
export function ndflScaleBetween(from: number, to: number): NdflResult {
  const lo = Math.max(0, Number.isFinite(from) ? from : 0);
  const hi = Math.max(lo, Number.isFinite(to) ? to : 0);
  if (hi === lo) return { bands: [], total: 0 };

  const bands: TaxBand[] = [];
  let previous = 0;
  for (const step of NDFL_SCALE) {
    const segmentStart = Math.max(lo, previous);
    const segmentEnd = Math.min(hi, step.upTo);
    if (segmentEnd > segmentStart) {
      const base = segmentEnd - segmentStart;
      bands.push({ rate: step.rate, base, tax: base * step.rate });
    }
    previous = step.upTo;
    if (previous >= hi) break;
  }

  return { bands, total: bands.reduce((sum, band) => sum + band.tax, 0) };
}

/** НДФЛ по общей пятиступенчатой шкале с нуля дохода. */
export function ndflScale(income: number): NdflResult {
  return ndflScaleBetween(0, income);
}

/** Какая шкала применяется к доходу указанного налогового года. */
export function investmentTaxRegime(year: number): "separate" | "combined" {
  return year >= COMBINED_SCALE_SINCE ? "combined" : "separate";
}

/**
 * НДФЛ с брокерской базы по правилам до 2027 года: 13% до 2,4 млн ₽, 15% с
 * превышения. Используется для доходов 2026 года и ранее.
 */
export function ndflBroker(base: number): NdflResult {
  const amount = Math.max(0, Number.isFinite(base) ? base : 0);
  if (amount === 0) return { bands: [], total: 0 };

  const lowBase = Math.min(amount, NDFL_BASE_THRESHOLD);
  const highBase = Math.max(0, amount - NDFL_BASE_THRESHOLD);

  const bands: TaxBand[] = [
    {
      rate: NDFL_RATE_LOW,
      base: lowBase,
      tax: lowBase * NDFL_RATE_LOW,
    },
  ];
  if (highBase > 0) {
    bands.push({
      rate: NDFL_RATE_HIGH,
      base: highBase,
      tax: highBase * NDFL_RATE_HIGH,
    });
  }

  return { bands, total: bands.reduce((sum, band) => sum + band.tax, 0) };
}

export interface InvestmentNdflResult extends NdflResult {
  /** Какая шкала применена */
  regime: "separate" | "combined";
  /** Средняя ставка по инвестиционной базе (total / base) */
  effectiveRate: number;
  /** Ставка, в которую попал последний рубль инвестиционного дохода */
  marginalRate: number;
}

/**
 * НДФЛ с облагаемого результата по ЦБ/ПФИ/ИИС за конкретный налоговый год.
 *
 * До 2027 — отдельная шкала 13/15% (прочий доход на ставку не влияет).
 * С 2027 — общая шкала: инвестиционный доход облагается «сверх» прочего
 * дохода (зарплата, ГПХ и т. п.), т. е. как налог с совокупности минус налог
 * без инвестиционного дохода.
 */
export function ndflInvestment(params: {
  base: number;
  /** Прочие доходы года, входящие в совокупность баз: зарплата, ГПХ */
  otherIncome?: number;
  /** Налоговый год; по умолчанию — последний год раздельных ставок (2026) */
  year?: number;
}): InvestmentNdflResult {
  const year = params.year ?? COMBINED_SCALE_SINCE - 1;
  const regime = investmentTaxRegime(year);
  const base = Math.max(0, Number.isFinite(params.base) ? params.base : 0);
  const rawOther = params.otherIncome ?? 0;
  const otherIncome = Math.max(0, Number.isFinite(rawOther) ? rawOther : 0);

  if (regime === "separate") {
    const result = ndflBroker(base);
    return {
      ...result,
      regime,
      effectiveRate: base > 0 ? result.total / base : 0,
      marginalRate:
        base > 0
          ? base > NDFL_BASE_THRESHOLD
            ? NDFL_RATE_HIGH
            : NDFL_RATE_LOW
          : 0,
    };
  }

  const result = ndflScaleBetween(otherIncome, otherIncome + base);
  const lastBand = result.bands[result.bands.length - 1];
  return {
    ...result,
    regime,
    effectiveRate: base > 0 ? result.total / base : 0,
    marginalRate: lastBand?.rate ?? 0,
  };
}

/** Минимальный срок владения ИИС-3: 5 лет для 2024–2026, дальше +1 год до 10. */
export function iisMinimumHoldingYears(contractYear: number): number {
  if (contractYear <= 2026) return 5;
  return Math.min(10, 5 + (contractYear - 2026));
}

export interface IisContributionDeduction {
  /** Взносы, принятые к вычету (в пределах лимита) */
  eligible: number;
  /** Возврат НДФЛ, ₽ */
  refund: number;
  /** Ограничение по фактически уплаченному НДФЛ, если он известен */
  limitedByPaidTax: boolean;
}

/**
 * Вычет по взносам ИИС-3: min(взносы; 400 000) × ставка НДФЛ,
 * но не больше фактически уплаченного за год налога (если он передан).
 *
 * Если передан годовой доход (annualIncome), возврат считается как разница
 * НДФЛ(доход) − НДФЛ(доход − взносы к вычету): на границе ступени шкалы это
 * точнее, чем «лимит × ставка». Лимит 400 000 ₽ общий со взносами по программам
 * долгосрочных сбережений (ПДС), число ИИС его не умножает.
 */
export function iisContributionDeduction(params: {
  deposits: number;
  ndflRate: number;
  paidNdfl?: number;
  limit?: number;
  /** Годовой доход для расчёта возврата по ступеням шкалы */
  annualIncome?: number;
}): IisContributionDeduction {
  const limit = params.limit ?? IIS_CONTRIBUTION_LIMIT;
  const eligible = Math.max(0, Math.min(params.deposits, limit));
  const rate = Math.max(0, Math.min(params.ndflRate, 0.22));

  const annualIncome = params.annualIncome;
  const raw =
    annualIncome !== undefined && Number.isFinite(annualIncome)
      ? ndflScale(annualIncome).total -
        ndflScale(Math.max(0, annualIncome - eligible)).total
      : eligible * rate;

  if (params.paidNdfl === undefined) {
    return { eligible, refund: raw, limitedByPaidTax: false };
  }
  const paid = Math.max(0, params.paidNdfl);
  const refund = Math.min(raw, paid);
  return { eligible, refund, limitedByPaidTax: refund < raw };
}

export interface IisIncomeResult {
  /** Часть финреза, освобождённая вычетом по доходу */
  taxFree: number;
  taxable: number;
  tax: number;
  /** Вычет доступен только после минимального срока */
  deductionAvailable: boolean;
  minimumYears: number;
  /** Какая шкала применена к неосвобождённой части */
  regime: "separate" | "combined";
}

/**
 * Налог при закрытии ИИС-3. После минимального срока действует вычет по доходу
 * до 30 млн ₽ (освобождённый доход в совокупность для шкалы не входит); при
 * досрочном закрытии он не применяется и вся база идёт по шкале года закрытия
 * (с 2027 — общей, вместе с прочими доходами).
 */
export function iisClosureTax(params: {
  finResult: number;
  contractYear: number;
  heldYears: number;
  /** Год закрытия: определяет шкалу. По умолчанию 2026 — прежние правила */
  year?: number;
  /** Прочие доходы года закрытия (зарплата) — для общей шкалы с 2027 */
  otherIncome?: number;
}): IisIncomeResult {
  const minimumYears = iisMinimumHoldingYears(params.contractYear);
  const deductionAvailable = params.heldYears >= minimumYears;
  const finResult = Math.max(0, params.finResult);

  const taxFree = deductionAvailable
    ? Math.min(finResult, IIS_INCOME_CAP)
    : 0;
  const taxable = Math.max(0, finResult - taxFree);
  const taxed = ndflInvestment({
    base: taxable,
    otherIncome: params.otherIncome,
    year: params.year,
  });
  return {
    taxFree,
    taxable,
    tax: taxed.total,
    deductionAvailable,
    minimumYears,
    regime: taxed.regime,
  };
}

/**
 * Возврат налога, полученного ранее по взносам, при досрочном закрытии ИИС-3
 * (ст. 219.2 п. 2 пп. 6): считается к уплате вместе с налогом на финрез.
 */
export function iisEarlyClosurePenalty(previousRefunds: number): number {
  return Math.max(0, previousRefunds);
}

export interface LossItem {
  year: string;
  amount: number;
}

export interface CarryForwardResult {
  /** Сколько убытка удалось зачесть в этом году */
  used: number;
  /** Налогооблагаемая база после зачёта */
  taxableBase: number;
  /** Остатки убытков, ещё не истёкшие */
  remaining: LossItem[];
  /** Убытки, у которых истёк 10-летний срок */
  expired: LossItem[];
}

/**
 * Перенос убытков прошлых лет: oldest-first, каждый убыток живёт 10 лет.
 * Применяется только к базе того же вида операций (в UI считаем, что вид один —
 * обращающиеся ЦБ).
 */
export function carryForwardLosses(
  losses: LossItem[],
  base: number,
  currentYear: number,
): CarryForwardResult {
  let taxableBase = Math.max(0, base);
  const remaining: LossItem[] = [];
  const expired: LossItem[] = [];
  let used = 0;

  const sorted = [...losses].sort((a, b) => a.year.localeCompare(b.year));
  for (const loss of sorted) {
    const lossYear = Number.parseInt(loss.year.slice(0, 4), 10);
    const age = Number.isFinite(lossYear) ? currentYear - lossYear : LOSS_CARRY_YEARS;
    if (age > LOSS_CARRY_YEARS) {
      expired.push(loss);
      continue;
    }
    const take = Math.min(Math.max(0, loss.amount), taxableBase);
    if (take > 0) {
      taxableBase -= take;
      used += take;
    }
    const left = Math.max(0, loss.amount - take);
    if (left > 0) remaining.push({ ...loss, amount: left });
  }

  return { used, taxableBase, remaining, expired };
}

/**
 * Сальдирование внутри одного брокера: суммы по всем его счетам складываются,
 * прибыль гасит убыток. ИИС в это не входит (ст. 214.9 п. 2).
 */
export function netBrokerResult(results: number[]): number {
  return results.reduce((sum, value) => sum + (Number.isFinite(value) ? value : 0), 0);
}
