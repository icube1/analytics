/**
 * НДФЛ по основной налоговой базе (зарплата, ГПХ, прочие доходы) — нужен, чтобы
 * понять ставку налогоплательщика и сколько налога он реально уплатил: от этого
 * зависит размер вычета по ИИС-3 и (с 2027 года) ставка по инвестиционному
 * доходу, который встаёт в общую шкалу «после» зарплаты.
 *
 * Шкала с 2025 года (ст. 224 п. 1 НК РФ): 13% до 2,4 млн ₽, 15% до 5 млн,
 * 18% до 20 млн, 20% до 50 млн, 22% свыше. Живёт в lib/tax.ts (NDFL_SCALE),
 * потому что с 2027 года это же шкала и для ЦБ.
 */
import {
  IIS_CONTRIBUTION_LIMIT,
  NDFL_SCALE,
  ndflBroker,
  ndflScale,
  type NdflResult,
} from "./tax";

/** НДФЛ по прогрессивной шкале основной базы. */
export function ndflPersonal(annualIncome: number): NdflResult {
  return ndflScale(annualIncome);
}

/** Ставка, которая применяется к последнему рублю дохода. */
export function marginalNdflRate(annualIncome: number): number {
  const income = Math.max(0, annualIncome || 0);
  for (const step of NDFL_SCALE) {
    if (income <= step.upTo) return step.rate;
  }
  return 0.22;
}

/**
 * Сценарий по ИИС-3: сколько вернут при заданном доходе и взносах.
 * Возврат = НДФЛ(доход) − НДФЛ(доход − взносы), но не больше уплаченного НДФЛ:
 * на границе ступени шкалы это точнее, чем «лимит × ставку».
 */
export function iisScenario(params: {
  annualIncome: number;
  deposits: number;
}): {
  rate: number;
  ndflTotal: number;
  refund: number;
  limitReason: "limit" | "paid-tax" | "none";
} {
  const { total } = ndflPersonal(params.annualIncome);
  const rate = marginalNdflRate(params.annualIncome);
  const income = Math.max(0, params.annualIncome || 0);
  const eligible = Math.min(
    Math.max(0, params.deposits),
    IIS_CONTRIBUTION_LIMIT,
  );
  const raw = total - ndflScale(Math.max(0, income - eligible)).total;
  const refund = Math.min(raw, total);
  const limitReason: "limit" | "paid-tax" | "none" =
    params.deposits > IIS_CONTRIBUTION_LIMIT && raw <= total
      ? "limit"
      : refund < raw
        ? "paid-tax"
        : "none";
  return { rate, ndflTotal: total, refund, limitReason };
}

/** Для обратной совместимости с брокерским расчётом. */
export { ndflBroker };
