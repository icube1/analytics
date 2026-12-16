"use client";

import { useEffect, useMemo, useState } from "react";
import {
  CartesianGrid,
  Line,
  LineChart,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import { ChartMoneyTooltip } from "@/components/chart-money-tooltip";
import { StatCard } from "@/components/stat-card";
import { fetchPortfolioDocument } from "@/lib/portfolio-storage";
import { formatMoney } from "@/lib/portfolio-wealth";
import type { PortfolioDocument } from "@/lib/portfolio-types";
import {
  buildInvestorJourney,
  CAPITAL_MILESTONE_THRESHOLDS,
  type InvestorJourney,
  type InvestorMilestone,
} from "@/lib/investor-journey";

const KIND_TONES: Record<
  InvestorMilestone["kind"],
  { dot: string; label: string }
> = {
  account: { dot: "bg-indigo-500", label: "Счёт" },
  snapshot: { dot: "bg-sky-500", label: "Выписка" },
  capital: { dot: "bg-emerald-500", label: "Капитал" },
  plan: { dot: "bg-violet-500", label: "Цель" },
  debt: { dot: "bg-amber-500", label: "Долг" },
  deposit: { dot: "bg-teal-500", label: "Пополнение" },
};

function formatMilestoneDate(date: string): string {
  if (/^\d{4}-\d{2}$/.test(date)) {
    const [year, month] = date.split("-").map(Number);
    return new Date(year, month - 1, 1).toLocaleDateString("ru-RU", {
      month: "long",
      year: "numeric",
    });
  }
  const parsed = new Date(date);
  if (Number.isNaN(parsed.getTime())) return date;
  return parsed.toLocaleDateString("ru-RU", {
    day: "numeric",
    month: "long",
    year: "numeric",
  });
}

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

function CapitalChart({ journey }: { journey: InvestorJourney }) {
  const data = journey.snapshots.map((snapshot) => ({
    label: snapshot.label,
    grandTotal: snapshot.grandTotal,
  }));

  if (data.length === 0) {
    return (
      <EmptyHint title="График роста капитала">
        Загрузите отчёты брокера на вкладке «Инвестиции» — появятся точки
        капитала по месяцам.
      </EmptyHint>
    );
  }

  return (
    <div>
      <div className="h-64 w-full">
        <ResponsiveContainer width="100%" height="100%">
          <LineChart data={data} margin={{ top: 8, right: 12, left: 4, bottom: 4 }}>
            <CartesianGrid
              strokeDasharray="3 3"
              className="stroke-zinc-200 dark:stroke-zinc-700"
            />
            <XAxis dataKey="label" tick={{ fontSize: 11 }} />
            <YAxis
              domain={["auto", "auto"]}
              tick={{ fontSize: 11 }}
              tickFormatter={(v: number) =>
                v >= 1_000_000
                  ? `${(v / 1_000_000).toFixed(1)}M`
                  : v >= 1000
                    ? `${Math.round(v / 1000)}k`
                    : String(v)
              }
            />
            <Tooltip content={<ChartMoneyTooltip />} />
            <Line
              type="monotone"
              dataKey="grandTotal"
              name="Капитал"
              stroke="#6366f1"
              strokeWidth={2.5}
              dot={{ fill: "#6366f1", r: 3, strokeWidth: 0 }}
              activeDot={{ r: 5 }}
              isAnimationActive={false}
            />
          </LineChart>
        </ResponsiveContainer>
      </div>
      {data.length < 2 && (
        <p className="mt-2 text-xs text-zinc-500 dark:text-zinc-400">
          Пока одна точка — загрузите ещё отчёт, чтобы увидеть динамику.
        </p>
      )}
    </div>
  );
}

function MilestonesSection({ journey }: { journey: InvestorJourney }) {
  if (journey.milestones.length === 0) {
    return (
      <EmptyHint title="Вех пока нет">
        Вехи появляются автоматически: первый счёт, первая выписка, рубежи
        капитала, сохранённые цели и погашение долга.
      </EmptyHint>
    );
  }

  return (
    <ol className="relative space-y-4 border-l border-zinc-200 pl-5 dark:border-zinc-700">
      {journey.milestones.map((milestone) => {
        const tone = KIND_TONES[milestone.kind];
        return (
          <li key={milestone.id} className="relative">
            <span
              className={`absolute -left-[27px] top-1.5 size-2.5 rounded-full ${tone.dot}`}
            />
            <div className="flex flex-wrap items-center gap-2">
              <span className="rounded-full bg-zinc-100 px-2 py-0.5 text-[11px] font-medium text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300">
                {tone.label}
              </span>
              <span className="text-xs text-zinc-400">
                {formatMilestoneDate(milestone.date)}
              </span>
            </div>
            <p className="mt-1 text-sm font-medium text-zinc-900 dark:text-zinc-100">
              {milestone.title}
            </p>
            <p className="mt-0.5 text-xs leading-relaxed text-zinc-500 dark:text-zinc-400">
              {milestone.description}
            </p>
          </li>
        );
      })}
    </ol>
  );
}

function PlansSection({ journey }: { journey: InvestorJourney }) {
  if (journey.planProgress.length === 0) {
    return (
      <EmptyHint title="Планов пока нет">
        Сохраните сценарий на вкладке «Инвестиции → Сложный процент» — здесь
        появится прогресс к цели и отклонение факта от плана.
      </EmptyHint>
    );
  }

  return (
    <ul className="space-y-4">
      {journey.planProgress.map((plan) => {
        const percent = plan.progressPercent;
        const clamped = percent == null ? 0 : Math.min(Math.max(percent, 0), 100);
        return (
          <li key={plan.planId}>
            <div className="flex flex-wrap items-baseline justify-between gap-2">
              <span className="font-medium text-zinc-800 dark:text-zinc-100">
                {plan.name}
              </span>
              <span className="text-sm tabular-nums text-zinc-500 dark:text-zinc-400">
                {percent == null ? "—" : `${percent.toFixed(0)}%`} · цель{" "}
                {formatMoney(plan.targetBalance)}
              </span>
            </div>
            <div className="mt-2 h-2 overflow-hidden rounded-full bg-zinc-100 dark:bg-zinc-800">
              <div
                className="h-full rounded-full bg-indigo-500 transition-all"
                style={{ width: `${clamped}%` }}
              />
            </div>
            <p className="mt-1 text-xs text-zinc-500 dark:text-zinc-400">
              {plan.deltaToPlan != null ? (
                <>
                  Отклонение от плана на этот месяц:{" "}
                  <span
                    className={
                      plan.deltaToPlan >= 0
                        ? "font-medium text-emerald-600 dark:text-emerald-400"
                        : "font-medium text-rose-600 dark:text-rose-400"
                    }
                  >
                    {plan.deltaToPlan >= 0 ? "+" : ""}
                    {formatMoney(plan.deltaToPlan)}
                  </span>
                </>
              ) : (
                <>На этот месяц точки плана нет — ориентир по целевой сумме.</>
              )}
            </p>
          </li>
        );
      })}
    </ul>
  );
}

function NextStepsSection({ journey }: { journey: InvestorJourney }) {
  const currentTotal = journey.capital?.currentTotal ?? 0;
  const nextThreshold = CAPITAL_MILESTONE_THRESHOLDS.find(
    (threshold) => threshold > currentTotal,
  );
  const nextPercent =
    nextThreshold != null && nextThreshold > 0
      ? Math.min(100, (currentTotal / nextThreshold) * 100)
      : null;

  return (
    <div className="space-y-4">
      {nextThreshold != null && nextPercent != null && (
        <div className="rounded-xl border border-indigo-200 bg-indigo-50/60 px-4 py-3 dark:border-indigo-900 dark:bg-indigo-950/30">
          <div className="flex flex-wrap items-baseline justify-between gap-2">
            <span className="text-sm font-medium text-indigo-900 dark:text-indigo-100">
              Следующая веха: {formatMoney(nextThreshold)}
            </span>
            <span className="text-sm tabular-nums text-indigo-700 dark:text-indigo-300">
              {nextPercent.toFixed(0)}%
            </span>
          </div>
          <div className="mt-2 h-2 overflow-hidden rounded-full bg-indigo-100 dark:bg-indigo-900/40">
            <div
              className="h-full rounded-full bg-indigo-500"
              style={{ width: `${nextPercent}%` }}
            />
          </div>
        </div>
      )}

      {journey.nextSteps.length === 0 ? (
        <p className="text-sm text-zinc-600 dark:text-zinc-300">
          История в порядке. Продолжайте пополнять портфель — новые вехи
          появятся сами.
        </p>
      ) : (
        <ul className="space-y-2">
          {journey.nextSteps.map((step, index) => (
            <li
              key={index}
              className="flex items-start gap-2 text-sm text-zinc-700 dark:text-zinc-200"
            >
              <span className="mt-0.5 text-indigo-500 dark:text-indigo-400">→</span>
              <span className="leading-relaxed">{step}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export function JourneyDashboard() {
  const [doc, setDoc] = useState<PortfolioDocument | null>(null);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      const loaded = await fetchPortfolioDocument();
      if (!cancelled) setDoc(loaded);
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const journey = useMemo(
    () => (doc ? buildInvestorJourney(doc) : null),
    [doc],
  );

  if (!doc || !journey) {
    return (
      <div className="flex min-h-[40vh] items-center justify-center text-zinc-500 dark:text-zinc-400">
        Загрузка сохранённых данных...
      </div>
    );
  }

  const capital = journey.capital;
  const returns = journey.returns;

  return (
    <main className="mx-auto flex w-full max-w-7xl flex-1 flex-col gap-6 px-4 py-6 sm:px-6 lg:py-8">
      <header className="max-w-3xl">
        <p className="text-xs font-semibold uppercase tracking-wide text-indigo-600 dark:text-indigo-300">
          Путь инвестора
        </p>
        <h1 className="mt-2 text-2xl font-semibold tracking-tight text-zinc-900 dark:text-zinc-50 sm:text-3xl">
          История, вехи и цели
        </h1>
        <p className="mt-2 text-sm leading-relaxed text-zinc-600 dark:text-zinc-300">
          Таймлайн строится на реальных данных: отчёты брокера, снапшоты
          капитала, сохранённые сценарии и история долга. Никаких обещаний
          доходности — только факт и ориентиры.
        </p>
      </header>

      {!journey.hasBrokerData && (
        <div className="rounded-2xl border border-dashed border-zinc-300 p-6 dark:border-zinc-700">
          <h2 className="font-semibold text-zinc-900 dark:text-zinc-50">
            Как начать
          </h2>
          <p className="mt-1 text-sm text-zinc-500 dark:text-zinc-400">
            Загрузите первый отчёт брокера на вкладке «Инвестиции» — появятся
            капитал, вехи и график роста.
          </p>
        </div>
      )}

      <section className="grid gap-3 [grid-template-columns:repeat(auto-fit,minmax(11.5rem,1fr))]">
        <StatCard
          label="Текущий капитал"
          value={capital ? formatMoney(capital.currentTotal) : "—"}
          hint="Брокер + другие активы"
          tone="accent"
        />
        <StatCard
          label="Прирост капитала"
          value={capital ? formatMoney(capital.growth) : "—"}
          hint={
            capital?.growthPercent != null
              ? `${capital.growthPercent >= 0 ? "+" : ""}${capital.growthPercent.toFixed(1)}% с первого снапшота`
              : "С первого снапшота"
          }
          tone={
            capital && capital.growth >= 0
              ? "income"
              : capital
                ? "expense"
                : "default"
          }
        />
        <StatCard
          label="Результат (P&L)"
          value={returns ? formatMoney(returns.pnl) : "—"}
          hint={
            returns?.pnlPercent != null
              ? `${returns.pnlPercent >= 0 ? "+" : ""}${returns.pnlPercent.toFixed(1)}% к вложенному`
              : "К вложенному капиталу"
          }
          tone={returns && returns.pnl >= 0 ? "income" : returns ? "expense" : "default"}
        />
        <StatCard
          label="Доходность (XIRR)"
          value={returns?.xirr != null ? `${returns.xirr.toFixed(1)}%` : "—"}
          hint={
            returns?.xirrReliable
              ? "Годовых, по денежным потокам"
              : returns?.xirr != null
                ? "Годовых (история короткая)"
                : "Появится с пополнениями"
          }
        />
        <StatCard
          label="Месяцев в истории"
          value={capital ? `${capital.monthsTracked}` : "0"}
          hint="Снапшотов портфеля"
        />
        {journey.debt && (
          <StatCard
            label="Погашено долга"
            value={formatMoney(journey.debt.reduced)}
            hint={`С пика ${formatMoney(journey.debt.peak)}`}
            tone={journey.debt.reduced > 0 ? "income" : "default"}
          />
        )}
      </section>

      <Section title="Рост капитала" hint="По снапшотам портфеля">
        <CapitalChart journey={journey} />
      </Section>

      <Section title="Таймлайн и вехи" hint="События из истории портфеля">
        <MilestonesSection journey={journey} />
      </Section>

      <Section
        title="Прогресс по целям"
        hint="Сохранённые сценарии сложного процента"
      >
        <PlansSection journey={journey} />
      </Section>

      <Section title="Что дальше">
        <NextStepsSection journey={journey} />
      </Section>
    </main>
  );
}
