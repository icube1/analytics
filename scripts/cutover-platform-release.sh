#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [[ "${PLATFORM_CUTOVER:-0}" != "1" ]]; then
  echo "Cutover disabled. Set PLATFORM_CUTOVER=1 to enable nginx vhosts and retire Next public routing." >&2
  exit 1
fi

APP_ROOT="${PLATFORM_APP_ROOT:-/opt/analytics-platform}"
STAGING_LINK="$APP_ROOT/staging/current"
SERVICE_NAME="${PLATFORM_FINANCE_API_SERVICE:-finance-api}"
NEXT_SERVICE="${PLATFORM_NEXT_SERVICE:-analytics}"

[[ -L "$STAGING_LINK" ]] || { echo "Missing staging release: $STAGING_LINK" >&2; exit 1; }

# ---------------------------------------------------------------------------
# Distribution-independent nginx layout detection.
#   Debian/Ubuntu: vhosts live in /etc/nginx/sites-available and are enabled
#                  via symlinks in /etc/nginx/sites-enabled; workers = www-data.
#   RHEL/AlmaLinux: nginx loads /etc/nginx/conf.d/*.conf directly (no sites-*
#                  dirs); workers = nginx.
# ---------------------------------------------------------------------------
detect_nginx_env() {
  NGINX_LAYOUT="conf.d"
  NGINX_CONF_DIR="/etc/nginx/conf.d"
  NGINX_ENABLED_DIR=""

  if [[ -d /etc/nginx/sites-available ]]; then
    NGINX_LAYOUT="sites"
    NGINX_CONF_DIR="/etc/nginx/sites-available"
    NGINX_ENABLED_DIR="/etc/nginx/sites-enabled"
  fi

  if getent group nginx >/dev/null 2>&1; then
    NGINX_WEB_GROUP="nginx"
  elif getent group www-data >/dev/null 2>&1; then
    NGINX_WEB_GROUP="www-data"
  else
    NGINX_WEB_GROUP="${PLATFORM_NGINX_GROUP:-nginx}"
    echo "Warning: no nginx/www-data group found; assuming '$NGINX_WEB_GROUP'" >&2
  fi
}

# Install one staging vhost from deploy/blue-green/<src>.conf.disabled.
# name is the base name without `.conf` (e.g. analytics-platform-site).
install_vhost() {
  local src="$1" name="$2"
  if [[ "$NGINX_LAYOUT" == "sites" ]]; then
    install -m 644 "$src" "$NGINX_CONF_DIR/$name"
    ln -sfn "$NGINX_CONF_DIR/$name" "$NGINX_ENABLED_DIR/$name"
  else
    # RHEL/Alma: every conf.d/*.conf is loaded automatically; no symlink needed.
    install -m 644 "$src" "$NGINX_CONF_DIR/$name.conf"
  fi
}

# Retire the Next.js public vhost (deploy/nginx-analytics.conf in production).
disable_next_vhost() {
  if [[ "$NGINX_LAYOUT" == "sites" ]]; then
    rm -f "$NGINX_ENABLED_DIR/analytics"
  else
    # conf.d only loads *.conf; rename to keep the vhost restorable on rollback.
    if [[ -e "$NGINX_CONF_DIR/analytics.conf" ]]; then
      mv "$NGINX_CONF_DIR/analytics.conf" "$NGINX_CONF_DIR/analytics.conf.disabled"
    fi
  fi
}

# Apply SELinux labels to installed files when enforcing (no-op otherwise).
selinux_relabel() {
  local path="$1"
  if command -v getenforce >/dev/null 2>&1 \
     && [[ "$(getenforce 2>/dev/null)" == "Enforcing" ]] \
     && command -v restorecon >/dev/null 2>&1; then
    restorecon -R "$path" || true
  fi
}

detect_nginx_env
echo "nginx layout: $NGINX_LAYOUT (conf=$NGINX_CONF_DIR, group=$NGINX_WEB_GROUP)"

PLATFORM_APP_ROOT="$APP_ROOT" bash "$ROOT/scripts/smoke-platform-release.sh"

install_vhost "$ROOT/deploy/blue-green/nginx-site-staging.conf.disabled"    analytics-platform-site
install_vhost "$ROOT/deploy/blue-green/nginx-app-staging.conf.disabled"     analytics-platform-app
install_vhost "$ROOT/deploy/blue-green/nginx-api-staging.conf.disabled"     analytics-platform-api
install_vhost "$ROOT/deploy/blue-green/nginx-metrics-staging.conf.disabled" analytics-platform-metrics

disable_next_vhost

selinux_relabel "$NGINX_CONF_DIR"
nginx -t
systemctl reload nginx
systemctl enable "$SERVICE_NAME"
systemctl restart "$SERVICE_NAME"

if systemctl is-active --quiet "$NEXT_SERVICE"; then
  systemctl stop "$NEXT_SERVICE" || true
  systemctl disable "$NEXT_SERVICE" || true
fi

echo "Platform cutover complete. Next public vhost disabled; staging configs are live."
