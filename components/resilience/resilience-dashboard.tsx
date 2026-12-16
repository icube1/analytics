"use client";

import { useEffect, useMemo, useState } from "react";
import {
  Bar,
  BarChart,
  CartesianGrid,
  Cell,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import { ChartMoneyTooltip } from "@/components/chart-money-tooltip";
import { StatCard } from "@/components/stat-card";
import { fetchPortfolioDocument } from "@/lib/portfolio-storage";
import type { PortfolioDocument } from "@/lib/portfolio-types";
import {
  computeResiliencePortfolio,
  computeResilienceVerdict,
  computeShockScenarios,
  formatRub0,
  HIGH_INTEREST_RATE_THRESHOLD,
  type ResiliencePortfolioSnapshot,
  type ResilienceVerdict,
  type ShockScenario,
} from "@/lib/resilience-portfolio";
import {
  createDefaultResilienceDocument,
  readResilienceDocument,
  writeResilienceDocument,
} from "@/lib/resilience-storage";

type VerdictLevel = ResilienceVerdict["level"];
type ScenarioVerdict = ShockScenario["verdict"];

const LEVEL_TONES: Record<
  VerdictLevel,
  { badge: string; card: string }
> = {
  strong: {
    badge: "bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-200",
    card: "border-emerald-200 bg-emerald-50/60 dark:border-emerald-900 dark:bg-emerald-950/30",
  },
  ok: {
    badge: "bg-indigo-100 text-indigo-800 dark:bg-indigo-950 dark:text-indigo-200",
    card: "border-indigo-200 bg-indigo-50/60 dark:border-indigo-900 dark:bg-indigo-950/30",
  },
  thin: {
    badge: "bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-200",
    card: "border-amber-200 bg-amber-50/60 dark:border-amber-900 dark:bg-amber-950/30",
  },
  critical: {
    badge: "bg-rose-100 text-rose-800 dark:bg-rose-950 dark:text-rose-200",
    card: "border-rose-200 bg-rose-50/60 dark:border-rose-900 dark:bg-rose-950/30",
  },
};

const SCENARIO_TONES: Record<
  ScenarioVerdict,
  { badge: string; label: string }
> = {
  ok: {
    badge: "bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-200",
    label: "В норме",
  },
  warn: {
    badge: "bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-200",
    label: "Внимание",
  },
  critical: {
    badge: "bg-rose-100 text-rose-800 dark:bg-rose-950 dark:text-rose-200",
    label: "Критично",
  },
};

const DEBT_LOAD_TONES: Record<
  string,
  { badge: string }
> = {
  low: { badge: "bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-200" },
  moderate: { badge: "bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-200" },
  high: { badge: "bg-rose-100 text-rose-800 dark:bg-rose-950 dark:text-rose-200" },
  unknown: { badge: "bg-zinc-100 text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300" },
};

function EmptyHint({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <div className="rounded-xl border border-dashed border-zinc-300 px-4 py-3 text-sm dark:border-zinc-700">
      <p className="font-medium text-zinc-600 dark:text-zinc-300">{title}</p>
      <p className="mt-1 text-xs leading-relaxed text-zinc-500 dark:text-zinc-400">
        {children}
      </p>
    </div>
  );
}

function monthsLabel(months: number | null): string {
  if (months == null) return "—";
  return `${months.toFixed(1)} мес.`;
}

function VerdictHeader({
  verdict,
  mandatory,
  onMandatoryChange,
}: {
  verdict: ResilienceVerdict;
  mandatory: number;
  onMandatoryChange: (value: number) => void;
}) {
  const tone = LEVEL_TONES[verdict.level];
  return (
    <section
      className={`rounded-2xl border p-5 ${tone.card}`}
      aria-live="polite"
    >
      <span
        className={`inline-flex items-center rounded-full px-3 py-1 text-xs font-semibold ${tone.badge}`}
      >
        {verdict.title}
      </span>
      <p className="mt-2 text-sm leading-relaxed text-zinc-700 dark:text-zinc-200">
        {verdict.summary}
      </p>
      <label className="mt-4 flex flex-wrap items-center gap-2 text-sm">
        <span className="font-medium text-zinc-700 dark:text-zinc-200">
          Обязательные расходы
        </span>
        <input
          type="number"
          min={0}
          step={1000}
          inputMode="numeric"
          value={mandatory || ""}
          placeholder="например, 80 000"
          onChange={(e) =>
            onMandatoryChange(Number.parseInt(e.target.value, 10) || 0)
          }
          className="w-36 rounded-md border border-zinc-300 bg-white px-2 py-1 text-sm tabular-nums focus:outline-none focus:ring-2 focus:ring-indigo-400 dark:border-zinc-700 dark:bg-zinc-950"
        />
        <span className="text-zinc-500 dark:text-zinc-400">₽/мес</span>
      </label>
      <p className="mt-1 text-xs text-zinc-500 dark:text-zinc-400">
        От этого зависят покрытие в месяцах и шок-сценарии. Сохраняется локально.
      </p>
    </section>
  );
}

function DebtStructureSection({
  snapshot,
}: {
  snapshot: ResiliencePortfolioSnapshot;
}) {
  const { debt } = snapshot;
  if (!snapshot.hasDebt) {
    return (
      <EmptyHint title="Структура долгов пуста">
        Добавьте долги в «Другие активы»: ипотеку/кредит как привязку к активу
        или отдельное обязательство — появятся остатки, платежи и средняя ставка.
      </EmptyHint>
    );
  }

  const items = [...debt.items].sort((a, b) => b.balance - a.balance);

  return (
    <div>
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <StatCard
          label="Остаток долга"
          value={formatRub0(debt.totalBalance)}
          tone="expense"
        />
        <StatCard
          label="Платежи / мес"
          value={formatRub0(debt.monthlyPayment)}
          tone="expense"
        />
        <StatCard
          label="Средняя ставка"
          value={`${debt.weightedAnnualRate.toFixed(1)}%`}
          hint="Взвешенная по остатку"
          tone={debt.weightedAnnualRate >= HIGH_INTEREST_RATE_THRESHOLD ? "warning" : "default"}
        />
        <StatCard
          label="Дорогой долг (≥15%)"
          value={formatRub0(debt.highInterestBalance)}
          tone={debt.highInterestBalance > 0 ? "expense" : "income"}
          hint="Остаток под высокую ставку"
        />
      </div>

      <div className="mt-4 overflow-x-auto">
        <table className="w-full min-w-[480px] text-left text-sm">
          <thead className="text-xs uppercase text-zinc-500 dark:text-zinc-400">
            <tr className="border-b border-zinc-200 dark:border-zinc-700">
              <th className="py-2 pr-4 font-medium">Долг</th>
              <th className="py-2 pr-4 text-right font-medium">Остаток</th>
              <th className="py-2 pr-4 text-right font-medium">Платёж/мес</th>
              <th className="py-2 text-right font-medium">Ставка</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-zinc-100 dark:divide-zinc-800">
            {items.map((item) => {
              const high = item.annualRate >= HIGH_INTEREST_RATE_THRESHOLD;
              return (
                <tr key={item.id}>
                  <td className="py-2 pr-4 font-medium">
                    {item.label}
                    {high && (
                      <span className="ml-2 rounded bg-rose-100 px-1.5 py-0.5 text-[10px] font-semibold text-rose-700 dark:bg-rose-950 dark:text-rose-300">
                        дорогой
                      </span>
                    )}
                  </td>
                  <td className="py-2 pr-4 text-right tabular-nums">
                    {formatRub0(item.balance)}
                  </td>
                  <td className="py-2 pr-4 text-right tabular-nums">
                    {item.monthlyPayment > 0 ? formatRub0(item.monthlyPayment) : "—"}
                  </td>
                  <td
                    className={`py-2 text-right tabular-nums ${
                      high
                        ? "font-semibold text-rose-600 dark:text-rose-400"
                        : "text-zinc-600 dark:text-zinc-300"
                    }`}
                  >
                    {item.annualRate > 0 ? `${item.annualRate.toFixed(1)}%` : "—"}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>

      {debt.highInterestBalance > 0 && (
        <p className="mt-3 rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-800 dark:border-rose-900 dark:bg-rose-950/40 dark:text-rose-200">
          {formatRub0(debt.highInterestBalance)} под ставку ≥{" "}
          {HIGH_INTEREST_RATE_THRESHOLD}% — это дороже типичной доходности
          портфеля, такой долг выгоднее гасить в приоритете.
        </p>
      )}
    </div>
  );
}

function DebtHistorySection({
  snapshot,
}: {
  snapshot: ResiliencePortfolioSnapshot;
}) {
  const { debtHistory } = snapshot;
  const data = debtHistory.map((point) => ({
    label: point.label,
    totalDebt: point.totalDebt,
  }));

  return (
    <div>
      {debtHistory.length < 2 ? (
        <EmptyHint title="История долга короткая">
          Загрузите ещё отчёты брокера или меняйте долги в «Других активах» —
          точки истории накопятся, и график погашения оживёт.
        </EmptyHint>
      ) : (
        <>
          <div className="h-56 w-full">
            <ResponsiveContainer width="100%" height="100%">
              <BarChart data={data} margin={{ top: 8, right: 12, left: 4, bottom: 4 }}>
                <CartesianGrid
                  strokeDasharray="3 3"
                  className="stroke-zinc-200 dark:stroke-zinc-700"
                />
                <XAxis dataKey="label" tick={{ fontSize: 11 }} />
                <YAxis
                  tick={{ fontSize: 11 }}
                  tickFormatter={(v: number) =>
                    v >= 1_000_000
                      ? `${(v / 1_000_000).toFixed(1)}M`
                      : v >= 1000
                        ? `${Math.round(v / 1000)}k`
                        : String(v)
                  }
                />
                <Tooltip content={<ChartMoneyTooltip />} cursor={{ fill: "rgba(99,102,241,0.06)" }} />
                <Bar dataKey="totalDebt" name="Долг" radius={[4, 4, 0, 0]}>
                  {data.map((point, index) => (
                    <Cell
                      key={point.label}
                      fill={index === data.length - 1 ? "#6366f1" : "#a5b4fc"}
                    />
                  ))}
                </Bar>
              </BarChart>
            </ResponsiveContainer>
          </div>
          {snapshot.debtPaid > 0 && (
            <p className="mt-2 text-xs text-emerald-700 dark:text-emerald-400">
              С первого наблюдения погашено {formatRub0(snapshot.debtPaid)} тела
              долга.
            </p>
          )}
        </>
      )}
    </div>
  );
}

function ShockScenariosSection({
  scenarios,
}: {
  scenarios: ShockScenario[];
}) {
  return (
    <ul className="space-y-2">
      {scenarios.map((scenario) => {
        const tone = SCENARIO_TONES[scenario.verdict];
        return (
          <li
            key={scenario.id}
            className="flex flex-wrap items-start justify-between gap-2 rounded-xl border border-zinc-100 px-3 py-2 dark:border-zinc-800"
          >
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-medium text-zinc-800 dark:text-zinc-100">
                  {scenario.label}
                </span>
                <span
                  className={`rounded-full px-2 py-0.5 text-[11px] font-semibold ${tone.badge}`}
                >
                  {tone.label}
                </span>
              </div>
              <p className="mt-1 text-xs leading-relaxed text-zinc-500 dark:text-zinc-400">
                {scenario.summary}
              </p>
            </div>
          </li>
        );
      })}
    </ul>
  );
}

function RecommendationsSection({ verdict }: { verdict: ResilienceVerdict }) {
  if (verdict.recommendations.length === 0) {
    return (
      <p className="text-sm text-zinc-600 dark:text-zinc-300">
        Явных слабых мест не найдено. Держите резерв пополненным и следите за
        дорогим долгом.
      </p>
    );
  }
  return (
    <ul className="space-y-2">
      {verdict.recommendations.map((rec, index) => (
        <li
          key={index}
          className="flex items-start gap-2 text-sm text-zinc-700 dark:text-zinc-200"
        >
          <span className="mt-0.5 text-indigo-500 dark:text-indigo-400">→</span>
          <span className="leading-relaxed">{rec}</span>
        </li>
      ))}
    </ul>
  );
}

function Section({
  title,
  hint,
  children,
}: {
  title: string;
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <section className="rounded-2xl border border-zinc-200 bg-white p-5 dark:border-zinc-800 dark:bg-zinc-900">
      <h2 className="font-semibold text-zinc-900 dark:text-zinc-50">{title}</h2>
      {hint && (
        <p className="mt-1 text-xs text-zinc-500 dark:text-zinc-400">{hint}</p>
      )}
      <div className="mt-4">{children}</div>
    </section>
  );
}

export function ResilienceDashboard() {
  const [doc, setDoc] = useState<PortfolioDocument | null>(null);
  const [mandatory, setMandatory] = useState<number>(0);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      const loaded = await fetchPortfolioDocument();
      if (cancelled) return;
      setDoc(loaded);
      const stored = readResilienceDocument();
      setMandatory(
        stored?.input.mandatoryMonthlyExpenses ?? 0,
      );
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const handleMandatoryChange = (value: number) => {
    setMandatory(value);
    const stored = readResilienceDocument();
    const input =
      stored?.input ?? createDefaultResilienceDocument().input;
    writeResilienceDocument({
      schemaVersion: 1,
      savedAt: new Date().toISOString(),
      input: { ...input, mandatoryMonthlyExpenses: value },
    });
  };

  const snapshot = useMemo(
    () => (doc ? computeResiliencePortfolio(doc) : null),
    [doc],
  );

  const verdict = useMemo(
    () => (snapshot ? computeResilienceVerdict(snapshot, mandatory) : null),
    [snapshot, mandatory],
  );

  const scenarios = useMemo(() => {
    if (!snapshot) return [];
    return computeShockScenarios({
      liquidReserves: snapshot.liquid.total,
      mandatoryMonthlyExpenses: mandatory,
      monthlyDebtService: snapshot.debt.monthlyPayment,
      debtBalance: snapshot.debt.totalBalance,
      weightedAnnualRate: snapshot.debt.weightedAnnualRate,
      monthlyIncome: snapshot.monthlyIncome,
    });
  }, [snapshot, mandatory]);

  if (!doc || !snapshot || !verdict) {
    return (
      <div className="flex min-h-[40vh] items-center justify-center text-zinc-500 dark:text-zinc-400">
        Загрузка сохранённых данных...
      </div>
    );
  }

  const monthsCovered =
    mandatory > 0 ? snapshot.liquid.total / mandatory : null;
  const debtRatioPercent =
    snapshot.debtLoad.ratio != null ? snapshot.debtLoad.ratio * 100 : null;
  const debtLoadTone = DEBT_LOAD_TONES[snapshot.debtLoad.verdict] ?? DEBT_LOAD_TONES.unknown;

  const isCompletelyEmpty =
    !snapshot.hasBrokerData &&
    !snapshot.hasReserves &&
    !snapshot.hasDebt &&
    !snapshot.hasIncomeData;

  return (
    <main className="mx-auto flex w-full max-w-7xl flex-1 flex-col gap-6 px-4 py-6 sm:px-6 lg:py-8">
      <header className="max-w-3xl">
        <p className="text-xs font-semibold uppercase tracking-wide text-indigo-600 dark:text-indigo-300">
          Устойчивость · финансовый щит
        </p>
        <h1 className="mt-2 text-2xl font-semibold tracking-tight text-zinc-900 dark:text-zinc-50 sm:text-3xl">
          Подушка, долг и сценарии шока
        </h1>
        <p className="mt-2 text-sm leading-relaxed text-zinc-600 dark:text-zinc-300">
          Оценка строится на реальных данных портфеля: ликвидность брокера и
          вкладов, структура долга, доход из «Счетов и налогов». Ничего не
          выдумывается и не отправляется на сервер.
        </p>
      </header>

      {isCompletelyEmpty && (
        <div className="rounded-2xl border border-dashed border-zinc-300 p-6 dark:border-zinc-700">
          <h2 className="font-semibold text-zinc-900 dark:text-zinc-50">
            С чего начать
          </h2>
          <p className="mt-1 text-sm text-zinc-500 dark:text-zinc-400">
            Пока данных нет — заполните портфель, и блоки оживут:
          </p>
          <ul className="mt-3 list-disc space-y-1 pl-5 text-sm text-zinc-600 dark:text-zinc-300">
            <li>
              Загрузите отчёт брокера на вкладке «Инвестиции» — появится
              ликвидная подушка.
            </li>
            <li>
              Добавьте вклады в «Другие активы» — они считаются ликвидным
              резервом.
            </li>
            <li>
              Укажите годовой доход в «Счета и налоги» — включится долговая
              нагрузка.
            </li>
            <li>
              Добавьте долги в «Другие активы» — появится структура и история
              долга.
            </li>
          </ul>
        </div>
      )}

      <VerdictHeader
        verdict={verdict}
        mandatory={mandatory}
        onMandatoryChange={handleMandatoryChange}
      />

      <section className="grid gap-3 [grid-template-columns:repeat(auto-fit,minmax(11.5rem,1fr))]">
        <StatCard
          label="Ликвидный резерв"
          value={formatRub0(snapshot.liquid.total)}
          hint={`брокер ${formatRub0(snapshot.liquid.brokerCash)} + вклады ${formatRub0(snapshot.liquid.depositLiquidity)}`}
          tone="accent"
        />
        <StatCard
          label="Покрытие месяцев"
          value={monthsLabel(monthsCovered)}
          hint={
            mandatory > 0
              ? `${formatRub0(mandatory)} обязательных трат/мес`
              : "Укажите обязательные расходы выше"
          }
          tone={
            monthsCovered == null
              ? "default"
              : monthsCovered >= 6
                ? "income"
                : monthsCovered >= 3
                  ? "accent"
                  : "warning"
          }
        />
        <StatCard
          label="Долговая нагрузка"
          value={debtRatioPercent != null ? `${debtRatioPercent.toFixed(0)}%` : "—"}
          hint={
            snapshot.debtLoad.verdict !== "unknown"
              ? `${snapshot.debtLoad.label} · платежи ${formatRub0(snapshot.debt.monthlyPayment)} / доход ${formatRub0(snapshot.monthlyIncome)}`
              : snapshot.debtLoad.label
          }
          tone={
            snapshot.debtLoad.verdict === "high"
              ? "expense"
              : snapshot.debtLoad.verdict === "moderate"
                ? "warning"
                : snapshot.debtLoad.verdict === "low"
                  ? "income"
                  : "default"
          }
        />
        <StatCard
          label="Чистый капитал"
          value={formatRub0(snapshot.netWorth)}
          hint={`активы ${formatRub0(snapshot.totalAssets)} − долг ${formatRub0(snapshot.debt.totalBalance)}`}
        />
      </section>

      {snapshot.debtLoad.verdict !== "low" && snapshot.debtLoad.verdict !== "unknown" && (
        <div className={`rounded-xl border border-amber-200 bg-amber-50 px-4 py-3 text-sm text-amber-800 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200 ${snapshot.debtLoad.verdict === "high" ? "border-rose-200 bg-rose-50 text-rose-800 dark:border-rose-900 dark:bg-rose-950/40 dark:text-rose-200" : ""}`}>
          <span className="font-medium">{snapshot.debtLoad.label}:</span>{" "}
          {snapshot.debtLoad.recommendation}
        </div>
      )}

      <Section
        title="Структура долгов"
        hint="Остатки, платежи и ставки; дорогой долг (≥15% годовых) подсвечен"
      >
        <DebtStructureSection snapshot={snapshot} />
      </Section>

      <Section title="История долга" hint="Остаток по снапшотам портфеля">
        <DebtHistorySection snapshot={snapshot} />
      </Section>

      <Section
        title="Шок-сценарии"
        hint="Сколько месяцев продержится подушка при разных ударах"
      >
        <ShockScenariosSection scenarios={scenarios} />
      </Section>

      <Section title="Рекомендации">
        <RecommendationsSection verdict={verdict} />
      </Section>
    </main>
  );
}
