"use client";

import { useCallback, useState } from "react";
import {
  CLOUD_SYNC_PRIVACY_COPY,
  isCloudSyncEnabledByUser,
  isWebSessionSyncFeatureEnabled,
  setCloudSyncEnabledByUser,
} from "@/lib/session-sync";
import { useSessionSync } from "./session-sync-provider";

export function CloudSyncPanel() {
  const featureOn = isWebSessionSyncFeatureEnabled();
  const { isAuthenticated } = useSessionSync();
  const [enabled, setEnabled] = useState(() => isCloudSyncEnabledByUser());

  const toggle = useCallback(() => {
    const next = !enabled;
    setCloudSyncEnabledByUser(next);
    setEnabled(next);
  }, [enabled]);

  if (!featureOn) return null;

  return (
    <section className="rounded-xl border border-zinc-200 bg-white p-4 text-sm dark:border-zinc-700 dark:bg-zinc-900">
      <div className="flex items-start justify-between gap-4">
        <div>
          <h3 className="font-medium text-zinc-900 dark:text-zinc-100">
            Синхронизация с сервером
          </h3>
          <p className="mt-1 text-zinc-600 dark:text-zinc-300">
            {CLOUD_SYNC_PRIVACY_COPY}
          </p>
        </div>
        <button
          type="button"
          role="switch"
          aria-checked={enabled}
          aria-label="Синхронизация с сервером"
          onClick={toggle}
          className={`relative inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-400 focus-visible:ring-offset-2 dark:focus-visible:ring-offset-zinc-900 ${
            enabled
              ? "border-indigo-600 bg-indigo-600"
              : "border-zinc-300 bg-zinc-200 dark:border-zinc-600 dark:bg-zinc-700"
          }`}
        >
          <span
            aria-hidden="true"
            className={`pointer-events-none block h-5 w-5 rounded-full bg-white shadow-sm transition-transform ${
              enabled ? "translate-x-[22px]" : "translate-x-0.5"
            }`}
          />
        </button>
      </div>
      <p className="mt-3 text-xs text-zinc-500 dark:text-zinc-400">
        {enabled
          ? isAuthenticated
            ? "Включена — данные синхронизируются между устройствами."
            : "Включена — войдите, чтобы синхронизировать данные."
          : "Выключена — данные хранятся только в этом браузере."}
      </p>
    </section>
  );
}
