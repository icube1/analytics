import {
  clientApiFetch,
  describeApiError,
  isPlatformMode,
  mapLegacyApiPathToV1,
  mapLegacyPathToV1Relative,
  platformApiFetch,
  redirectToLogin,
} from "@/lib/platform-api";
import {
  CSRF_HEADER,
  getTokenStorage,
  resetTokenStorageForTests,
} from "@/lib/session-sync";

const FLAG_KEY = "VITE_WEB_SESSION_SYNC";

function setPlatformFlag(value: string | undefined): void {
  if (value === undefined) {
    delete process.env[FLAG_KEY];
  } else {
    process.env[FLAG_KEY] = value;
  }
}

describe("platform-api path mapping", () => {
  it("maps every legacy route to its /api/v1 relative form", () => {
    const cases: Array<[string, string]> = [
      ["/api/portfolio", "/portfolio"],
      ["/api/portfolio/list", "/portfolio/list"],
      ["/api/portfolio/summary", "/portfolio/summary"],
      ["/api/portfolio/account", "/portfolio/account"],
      ["/api/backup", "/backup"],
      ["/api/backup/full", "/backup/full"],
      ["/api/backup/import", "/backup/import"],
      ["/api/statements", "/statements"],
      ["/api/market-benchmark", "/market-benchmark"],
      ["/api/auth/login", "/auth/login"],
      ["/api/auth/logout", "/auth/logout"],
      ["/api/auth/me", "/auth/me"],
    ];
    for (const [legacy, relative] of cases) {
      expect(mapLegacyPathToV1Relative(legacy)).toBe(relative);
      expect(mapLegacyApiPathToV1(legacy)).toBe(`/api/v1${relative}`);
    }
  });

  it("preserves query strings", () => {
    expect(mapLegacyApiPathToV1("/api/portfolio?portfolio=alpha")).toBe(
      "/api/v1/portfolio?portfolio=alpha",
    );
    expect(
      mapLegacyApiPathToV1("/api/portfolio/account?portfolio=a&account=b"),
    ).toBe("/api/v1/portfolio/account?portfolio=a&account=b");
    expect(mapLegacyApiPathToV1("/api/market-benchmark?from=2026-01-01&to=2026-02-01")).toBe(
      "/api/v1/market-benchmark?from=2026-01-01&to=2026-02-01",
    );
  });

  it("routes unknown /api/* paths under /api/v1", () => {
    expect(mapLegacyApiPathToV1("/api/unknown-thing")).toBe(
      "/api/v1/unknown-thing",
    );
  });
});

describe("platform-api mode switch", () => {
  afterEach(() => {
    setPlatformFlag(undefined);
  });

  it("is off by default", () => {
    setPlatformFlag(undefined);
    expect(isPlatformMode()).toBe(false);
  });

  it("is on when VITE_WEB_SESSION_SYNC=1", () => {
    setPlatformFlag("1");
    expect(isPlatformMode()).toBe(true);
  });
});

describe("platform-api fetch routing", () => {
  const originalFetch = global.fetch;

  beforeEach(() => {
    resetTokenStorageForTests();
    Object.defineProperty(globalThis, "sessionStorage", {
      configurable: true,
      value: {
        _map: new Map<string, string>(),
        getItem(key: string) {
          return this._map.get(key) ?? null;
        },
        setItem(key: string, value: string) {
          this._map.set(key, value);
        },
        removeItem(key: string) {
          this._map.delete(key);
        },
        clear() {
          this._map.clear();
        },
      },
    });
  });

  afterEach(() => {
    global.fetch = originalFetch;
    resetTokenStorageForTests();
    setPlatformFlag(undefined);
  });

  it("keeps legacy paths when the flag is off", async () => {
    setPlatformFlag(undefined);
    const fetchMock = jest
      .spyOn(global, "fetch")
      .mockResolvedValue(new Response("{}", { status: 200 }));

    await clientApiFetch("/api/backup", { method: "POST", body: "{}" });

    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock).toHaveBeenCalledWith(
      "/api/backup",
      expect.objectContaining({ method: "POST" }),
    );
    fetchMock.mockRestore();
  });

  it("routes to /api/v1 and attaches CSRF for mutations in platform mode", async () => {
    setPlatformFlag("1");
    getTokenStorage("web").setCsrfToken("csrf-token");

    let capturedUrl = "";
    let capturedCsrf = "";
    global.fetch = jest.fn(async (input, init) => {
      capturedUrl = String(input);
      capturedCsrf = new Headers(init?.headers).get(CSRF_HEADER) ?? "";
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }) as typeof fetch;

    await platformApiFetch("/api/backup", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: "{}",
    });

    expect(capturedUrl).toBe("/api/v1/backup");
    expect(capturedCsrf).toBe("csrf-token");
  });

  it("does not attach CSRF for GET requests", async () => {
    setPlatformFlag("1");
    getTokenStorage("web").setCsrfToken("csrf-token");

    let capturedCsrf = "";
    global.fetch = jest.fn(async (_input, init) => {
      capturedCsrf = new Headers(init?.headers).get(CSRF_HEADER) ?? "";
      return new Response(JSON.stringify({ portfolios: [] }), { status: 200 });
    }) as typeof fetch;

    await platformApiFetch("/api/portfolio/list");

    expect(capturedCsrf).toBe("");
  });
});

describe("platform-api errors", () => {
  it("maps statuses to Russian messages", () => {
    expect(describeApiError(401, "fallback")).toBe("Сессия истекла. Войдите снова.");
    expect(describeApiError(413, "fallback")).toMatch(/слишком большие/);
    expect(describeApiError(400, "fallback")).toBe("Неверные данные запроса.");
    expect(describeApiError(500, "fallback")).toBe("fallback");
  });

  it("redirects to /login preserving hash routing", () => {
    const assign = jest.fn();
    const originalWindow = global.window;
    global.window = {
      location: {
        pathname: "/investments",
        search: "",
        hash: "#/investments",
        assign,
      },
    } as unknown as Window & typeof globalThis;

    redirectToLogin();

    expect(assign).toHaveBeenCalledWith("/investments#/login");

    if (originalWindow) {
      global.window = originalWindow;
    } else {
      // @ts-expect-error cleanup test shim
      delete global.window;
    }
  });
});
