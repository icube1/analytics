#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

APP_ROOT="${PLATFORM_APP_ROOT:-/opt/analytics-platform}"
STAGING_LINK="$APP_ROOT/staging/current"
DATA_DIR="${PLATFORM_DATA_DIR:-$APP_ROOT/data}"
FINANCE_API_BIND="${FINANCE_API_BIND:-127.0.0.1:8080}"
SERVICE_NAME="${PLATFORM_FINANCE_API_SERVICE:-finance-api}"
TIMEOUT_SECS="${PLATFORM_SMOKE_TIMEOUT_SECS:-30}"
REPORT_DIR="${CI_REPORT_DIR:-$ROOT/ci-reports}"
LOCAL_PID=""

cleanup_local() {
  if [[ -n "$LOCAL_PID" ]] && kill -0 "$LOCAL_PID" 2>/dev/null; then
    kill "$LOCAL_PID" 2>/dev/null || true
    wait "$LOCAL_PID" 2>/dev/null || true
  fi
}
trap cleanup_local EXIT

human_bytes() {
  numfmt --to=iec-i --suffix=B "$1" 2>/dev/null || echo "${1} bytes"
}

service_rss_kb() {
  local pid="$1"
  if [[ -n "$pid" && "$pid" != "0" && -r "/proc/$pid/status" ]]; then
    awk '/VmRSS:/ {print $2}' "/proc/$pid/status"
  else
    echo 0
  fi
}

wait_for_health() {
  local url="$1"
  local deadline=$((SECONDS + TIMEOUT_SECS))
  while ((SECONDS < deadline)); do
    if curl -fsS "$url" >/dev/null 2>&1; then
      return 0
    fi
    sleep 1
  done
  return 1
}

# Extract a scalar from a JSON document by dotted path, without requiring jq.
# Prefers python3, then node, then jq (whichever is available). Prints the raw
# value and returns 0 only when a non-null value is found; returns non-zero for
# a missing/null key or when no JSON tool exists. Callers fall back to a default.
json_path() {
  local json_text="$1" path="$2" val=""
  if command -v python3 >/dev/null 2>&1; then
    if val="$(printf '%s' "$json_text" | python3 -c '
import sys, json
try:
    doc = json.load(sys.stdin)
except Exception:
    sys.exit(1)
for key in sys.argv[1].split("."):
    if not isinstance(doc, dict) or key not in doc:
        sys.exit(1)
    doc = doc[key]
if doc is None:
    sys.exit(1)
if isinstance(doc, bool):
    sys.stdout.write("true" if doc else "false")
else:
    sys.stdout.write(str(doc))
' "$path")"; then
      printf '%s' "$val"
      return 0
    fi
    return 1
  fi
  if command -v node >/dev/null 2>&1; then
    if val="$(printf '%s' "$json_text" | node -e '
let s = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (c) => { s += c; });
process.stdin.on("end", () => {
  try {
    let v = JSON.parse(s);
    for (const k of process.argv[1].split(".")) {
      if (v === null || typeof v !== "object" || !(k in v)) process.exit(1);
      v = v[k];
    }
    if (v === null || v === undefined) process.exit(1);
    process.stdout.write(typeof v === "string" ? v : JSON.stringify(v));
  } catch { process.exit(1); }
});
' "$path")"; then
      printf '%s' "$val"
      return 0
    fi
    return 1
  fi
  if command -v jq >/dev/null 2>&1; then
    if val="$(printf '%s' "$json_text" | jq -er ".$path")"; then
      printf '%s' "$val"
      return 0
    fi
    return 1
  fi
  echo "json_path: no JSON tool available (install python3, node, or jq)" >&2
  return 1
}

[[ -L "$STAGING_LINK" ]] || { echo "Missing staging release symlink: $STAGING_LINK" >&2; exit 1; }
RELEASE_DIR="$(readlink -f "$STAGING_LINK")"
MANIFEST="$RELEASE_DIR/manifest.json"
[[ -f "$MANIFEST" ]] || { echo "Missing manifest: $MANIFEST" >&2; exit 1; }

echo "=== Platform release smoke ($RELEASE_DIR) ==="

for path in \
  "$RELEASE_DIR/finance-api/bin/finance-api" \
  "$RELEASE_DIR/finance-api/bin/finance-api-migrate" \
  "$RELEASE_DIR/web/dist/index.html" \
  "$RELEASE_DIR/site/dist/index.html" \
  "$RELEASE_DIR/metrics-dashboard/dist/index.html" \
  "$RELEASE_DIR/next/server.js"; do
  [[ -e "$path" ]] || { echo "Missing artifact: $path" >&2; exit 1; }
done

[[ -d "$DATA_DIR" ]] || install -d -m 700 "$DATA_DIR"

HEALTH_URL="http://${FINANCE_API_BIND}/health"
rss_kb=0

if [[ "${PLATFORM_SMOKE_LOCAL:-0}" == "1" ]]; then
  export FINANCE_API_ENV=production
  export FINANCE_API_BIND
  export FINANCE_API_DATA_DIR="$DATA_DIR"
  "$RELEASE_DIR/finance-api/bin/finance-api" >/dev/null 2>&1 &
  LOCAL_PID="$!"
  sleep 1
  rss_kb="$(service_rss_kb "$LOCAL_PID")"
elif systemctl is-active --quiet "$SERVICE_NAME" 2>/dev/null; then
  rss_kb="$(service_rss_kb "$(systemctl show -p MainPID --value "$SERVICE_NAME")")"
else
  echo "Starting $SERVICE_NAME for smoke"
  systemctl start "$SERVICE_NAME"
  rss_kb="$(service_rss_kb "$(systemctl show -p MainPID --value "$SERVICE_NAME")")"
fi

if ! wait_for_health "$HEALTH_URL"; then
  echo "Health check timed out: $HEALTH_URL" >&2
  systemctl status "$SERVICE_NAME" --no-pager 2>/dev/null || true
  exit 1
fi

health_json="$(curl -fsS "$HEALTH_URL")"
db_status="$(json_path "$health_json" database || true)"
if [[ "$db_status" != "ok" ]]; then
  echo "Migration/DB check failed: $health_json" >&2
  exit 1
fi

BACKUP_FIXTURE="$ROOT/fixtures/finance-api/backup-v1-minimal.json"
if [[ -f "$RELEASE_DIR/finance-api/bin/finance-api-migrate" && -f "$BACKUP_FIXTURE" ]]; then
  MIGRATE_DATA="$(mktemp -d)"
  checksum_json="$(FINANCE_API_DATA_DIR="$MIGRATE_DATA" RUST_LOG=off \
    "$RELEASE_DIR/finance-api/bin/finance-api-migrate" checksum \
      --backup "$BACKUP_FIXTURE")"
  fingerprint="$(json_path "$checksum_json" sourceFingerprint || true)"
  if [[ -z "$fingerprint" ]]; then
    echo "Migration checksum missing sourceFingerprint: $checksum_json" >&2
    exit 1
  fi
  rm -rf "$MIGRATE_DATA"
fi

manifest_json="$(cat "$MANIFEST")"
finance_api_bytes="$(json_path "$manifest_json" components.financeApiBytes || true)"; finance_api_bytes="${finance_api_bytes:-0}"
migrate_bytes="$(json_path "$manifest_json" components.financeApiMigrateBytes || true)"; migrate_bytes="${migrate_bytes:-0}"
web_bytes="$(json_path "$manifest_json" components.webDistBytes || true)"; web_bytes="${web_bytes:-0}"
site_bytes="$(json_path "$manifest_json" components.siteDistBytes || true)"; site_bytes="${site_bytes:-0}"
metrics_bytes="$(json_path "$manifest_json" components.metricsDistBytes || true)"; metrics_bytes="${metrics_bytes:-0}"
next_bytes="$(json_path "$manifest_json" components.nextFallbackBytes || true)"; next_bytes="${next_bytes:-0}"

mkdir -p "$REPORT_DIR"
cat >"$REPORT_DIR/platform-smoke.json" <<EOF
{
  "releaseDir": "$RELEASE_DIR",
  "health": $health_json,
  "financeApiRssKb": $rss_kb,
  "artifactBytes": {
    "financeApi": $finance_api_bytes,
    "financeApiMigrate": $migrate_bytes,
    "web": $web_bytes,
    "site": $site_bytes,
    "metrics": $metrics_bytes,
    "nextFallback": $next_bytes
  }
}
EOF

echo "Health OK: $health_json"
echo "finance-api RSS: ${rss_kb} KiB"
echo "Artifacts:"
echo "  finance-api: $(human_bytes "$finance_api_bytes")"
echo "  migrate:     $(human_bytes "$migrate_bytes")"
echo "  web:         $(human_bytes "$web_bytes")"
echo "  site:        $(human_bytes "$site_bytes")"
echo "  metrics:     $(human_bytes "$metrics_bytes")"
echo "  next:        $(human_bytes "$next_bytes")"
echo "Smoke passed"
