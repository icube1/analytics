export const CLOUD_SYNC_PREF_KEY = "analytics.cloud-sync.enabled.v1";

export const CLOUD_SYNC_PRIVACY_COPY = [
  "Портфель и выписки хранятся на вашем сервере и доступны с других устройств.",
  "Пароль на устройстве не сохраняется — только сессия входа.",
  "Синхронизацию можно выключить в любой момент: локальные данные останутся в браузере.",
].join(" ");

export function isCloudSyncEnabledByUser(): boolean {
  if (typeof localStorage === "undefined") return false;
  return localStorage.getItem(CLOUD_SYNC_PREF_KEY) === "1";
}

export function setCloudSyncEnabledByUser(enabled: boolean): void {
  if (typeof localStorage === "undefined") return;
  if (enabled) localStorage.setItem(CLOUD_SYNC_PREF_KEY, "1");
  else localStorage.removeItem(CLOUD_SYNC_PREF_KEY);
}
