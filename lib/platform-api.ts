/**
 * Platform (finance-api) client routing.
 *
 * The Vite SPA (`apps/web`) is deployed against the Rust finance-api. When the
 * platform mode flag (`VITE_WEB_SESSION_SYNC=1`) is set, every network call
 * from `lib/` and shared `components/` must target the `/api/v1/*` routes
 * instead of the legacy Next.js `/api/*` routes, and must authenticate with the
 * `finance_session` HttpOnly cookie plus the `x-csrf-token` header on
 * mutations.
 *
 * This module is the single switch for that: callers use `clientApiFetch` /
 * `clientApiUrl`, and the routing + CSRF mechanics are delegated to the
 * existing `session-sync` transport so there is exactly one implementation of
 * the cookie/CSRF logic.
 */
import { apiFetch, apiUrl } from "./api-base";
import { isWebSessionSyncFeatureEnabled } from "./session-sync/feature-flags";
import { authenticatedFetch } from "./session-sync/transport";

/**
 * Legacy path → v1-relative path (relative to `/api/v1`). `authenticatedFetch`
 * already prepends `/api/v1`, so callers pass the relative path to it.
 */
const RELATIVE_REWRITES: Record<string, string> = {
  "/api/portfolio": "/portfolio",
  "/api/portfolio/list": "/portfolio/list",
  "/api/portfolio/summary": "/portfolio/summary",
  "/api/portfolio/account": "/portfolio/account",
  "/api/backup": "/backup",
  "/api/backup/full": "/backup/full",
  "/api/backup/import": "/backup/import",
  "/api/statements": "/statements",
  "/api/market-benchmark": "/market-benchmark",
  "/api/auth/login": "/auth/login",
  "/api/auth/logout": "/auth/logout",
  "/api/auth/me": "/auth/me",
};

function splitQuery(path: string): { pathname: string; query: string } {
  const index = path.indexOf("?");
  if (index < 0) return { pathname: path, query: "" };
  return { pathname: path.slice(0, index), query: path.slice(index) };
}

/** Maps a legacy `/api/*` path to its `/api/v1`-relative form, preserving query. */
export function mapLegacyPathToV1Relative(path: string): string {
  const { pathname, query } = splitQuery(path);
  let relative = RELATIVE_REWRITES[pathname];
  if (!relative) {
    if (pathname.startsWith("/api/auth/")) {
      relative = `/auth${pathname.slice("/api/auth".length)}`;
    } else if (pathname.startsWith("/api/")) {
      // Unknown legacy endpoint: route to the same path under /api/v1.
      relative = pathname.slice("/api".length);
    } else {
      relative = pathname;
    }
  }
  return `${relative}${query}`;
}

/** Full `/api/v1/*` path for a legacy `/api/*` path (used by tests and URLs). */
export function mapLegacyApiPathToV1(path: string): string {
  return `/api/v1${mapLegacyPathToV1Relative(path)}`;
}

/** True when the SPA is built for the finance-api platform backend. */
export function isPlatformMode(): boolean {
  return isWebSessionSyncFeatureEnabled();
}

export function platformApiUrl(path: string): string {
  return apiUrl(mapLegacyApiPathToV1(path));
}

/**
 * Redirect to the SPA login route. Preserves hash routing (Capacitor builds
 * use a `#/...` router) so the redirect works in both router modes.
 */
export function redirectToLogin(): void {
  if (typeof window === "undefined") return;
  const base = `${window.location.pathname}${window.location.search}`;
  if (window.location.hash) {
    window.location.assign(`${base}#/login`);
  } else {
    window.location.assign("/login");
  }
}

/**
 * Platform fetch: routes to `/api/v1/*` via the session-sync transport
 * (cookie + CSRF). A 401 means the cookie session is gone → redirect to login.
 */
export async function platformApiFetch(
  path: string,
  init?: RequestInit,
): Promise<Response> {
  const response = await authenticatedFetch(
    mapLegacyPathToV1Relative(path),
    init,
  );
  if (response.status === 401) {
    redirectToLogin();
  }
  return response;
}

/** Single helper for lib/components: platform mode → /api/v1, else legacy. */
export function clientApiFetch(
  path: string,
  init?: RequestInit,
): Promise<Response> {
  if (isPlatformMode()) return platformApiFetch(path, init);
  return apiFetch(path, init);
}

export function clientApiUrl(path: string): string {
  return isPlatformMode() ? platformApiUrl(path) : apiUrl(path);
}

/** Human-readable Russian message for common finance-api error statuses. */
export function describeApiError(status: number, fallback: string): string {
  switch (status) {
    case 401:
      return "Сессия истекла. Войдите снова.";
    case 403:
      return "Доступ запрещён (CSRF). Обновите страницу и попробуйте снова.";
    case 409:
      return "Данные изменились на другом устройстве. Обновите страницу.";
    case 413:
      return "Данные слишком большие для отправки. Уменьшите размер файла.";
    case 400:
      return "Неверные данные запроса.";
    default:
      return fallback;
  }
}
