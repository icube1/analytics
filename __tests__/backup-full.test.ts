import fs from "node:fs";
import path from "node:path";

/**
 * Временный корень проекта: подменяем project-paths, чтобы API писал
 * в sandbox, а не в data/ проекта.
 */
jest.mock("@/lib/project-paths", () => {
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  const nodeFs = require("node:fs") as typeof import("node:fs");
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  const nodePath = require("node:path") as typeof import("node:path");
  const root = () => String(process.env.ANALYTICS_TEST_PROJECT_ROOT);
  return {
    getProjectRoot: () => root(),
    getDataDir: () => nodePath.join(root(), "data"),
    getStatementsDir: () => nodePath.join(root(), "statements"),
    ensureDataDir: () => {
      const dir = nodePath.join(root(), "data");
      nodeFs.mkdirSync(dir, { recursive: true });
      return dir;
    },
    ensureStatementsDir: () => {
      const dir = nodePath.join(root(), "statements");
      nodeFs.mkdirSync(dir, { recursive: true });
      return dir;
    },
  };
});

import { GET as getFullBackup } from "@/app/api/backup/full/route";
import { POST as postBackup } from "@/app/api/backup/route";
import { POST as postImport } from "@/app/api/backup/import/route";
import { DEFAULT_DOCUMENT, type PortfolioDocument } from "@/lib/portfolio-types";

const ROOT = path.join(
  process.env.TMPDIR ?? process.env.TEMP ?? ".",
  `analytics-backup-full-${process.pid}`,
);
const DATA = path.join(ROOT, "data");
const PORTFOLIOS = path.join(DATA, "portfolios");
const STATEMENTS = path.join(ROOT, "statements");

function portfolioFile(id: string): string {
  return path.join(PORTFOLIOS, `${id}.json`);
}

function readJson(file: string): Record<string, unknown> {
  return JSON.parse(fs.readFileSync(file, "utf-8")) as Record<string, unknown>;
}

function jsonRequest(url: string, method: string, body: unknown): Request {
  return new Request(url, {
    method,
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
}

function writePortfolio(id: string, extra: Partial<PortfolioDocument> = {}): void {
  const doc = { ...DEFAULT_DOCUMENT, id, ...extra };
  fs.writeFileSync(portfolioFile(id), JSON.stringify(doc), "utf-8");
}

function statementNames(): string[] {
  return fs.existsSync(STATEMENTS)
    ? fs.readdirSync(STATEMENTS).sort()
    : [];
}

describe("бэкап v2: полный снимок сервера и безопасный пуш", () => {
  beforeAll(() => {
    process.env.ANALYTICS_TEST_PROJECT_ROOT = ROOT;
    // без настроенных креденшелов requireServerAuth пропускает в test-окружении
    delete process.env.ANALYTICS_AUTH_USER;
    delete process.env.ANALYTICS_AUTH_PASSWORD;
    fs.rmSync(ROOT, { recursive: true, force: true });
    fs.mkdirSync(PORTFOLIOS, { recursive: true });
    fs.mkdirSync(STATEMENTS, { recursive: true });
  });

  afterAll(() => {
    fs.rmSync(ROOT, { recursive: true, force: true });
    delete process.env.ANALYTICS_TEST_PROJECT_ROOT;
  });

  beforeEach(() => {
    fs.rmSync(DATA, { recursive: true, force: true });
    fs.rmSync(STATEMENTS, { recursive: true, force: true });
    fs.mkdirSync(PORTFOLIOS, { recursive: true });
    fs.mkdirSync(STATEMENTS, { recursive: true });
  });

  it("GET /api/backup/full отдаёт все портфели, taxProfile и сырые выписки", async () => {
    writePortfolio("default", {
      title: "Основной",
      taxProfile: { annualIncome: 3_000_000, taxYear: 2027 },
    } as Partial<PortfolioDocument>);
    writePortfolio("alpha", { title: "Альфа" } as Partial<PortfolioDocument>);
    fs.writeFileSync(path.join(STATEMENTS, "one.csv"), "a,b\n1,2\n", "utf-8");
    fs.writeFileSync(path.join(STATEMENTS, "two.csv"), "a,b\n3,4\n", "utf-8");

    const response = await getFullBackup(
      new Request("http://localhost/api/backup/full"),
    );
    expect(response.status).toBe(200);
    const body = (await response.json()) as {
      formatVersion: number;
      activePortfolioId: string;
      portfolios: { id: string; taxProfile?: { annualIncome?: number } }[];
      statements: { fileName: string; content: string }[];
    };

    expect(body.formatVersion).toBe(2);
    expect(body.activePortfolioId).toBe("default");
    expect(body.portfolios.map((doc) => doc.id).sort()).toEqual([
      "alpha",
      "default",
    ]);
    const main = body.portfolios.find((doc) => doc.id === "default");
    expect(main?.taxProfile?.annualIncome).toBe(3_000_000);
    expect(body.statements.map((item) => item.fileName).sort()).toEqual([
      "one.csv",
      "two.csv",
    ]);
    expect(body.statements.find((item) => item.fileName === "one.csv")?.content).toBe(
      "a,b\n1,2\n",
    );
  });

  it("POST /api/backup (пуш из браузера) не затирает taxProfile и не удаляет выписки", async () => {
    writePortfolio("default", {
      title: "Основной",
      taxProfile: { annualIncome: 3_000_000, taxYear: 2027 },
    } as Partial<PortfolioDocument>);
    fs.writeFileSync(path.join(STATEMENTS, "keep.csv"), "x\n1\n", "utf-8");

    // «Чужой» браузер: документ без налогового профиля и без выписок
    const legacyPush = {
      formatVersion: 1,
      exportedAt: new Date().toISOString(),
      portfolio: { ...DEFAULT_DOCUMENT, id: "default", title: "Основной" },
      statements: [],
    };
    const response = await postBackup(
      jsonRequest("http://localhost/api/backup", "POST", legacyPush),
    );
    expect(response.status).toBe(200);

    const stored = readJson(portfolioFile("default")) as {
      taxProfile?: { annualIncome?: number; taxYear?: number };
    };
    expect(stored.taxProfile?.annualIncome).toBe(3_000_000);
    expect(stored.taxProfile?.taxYear).toBe(2027);
    expect(statementNames()).toEqual(["keep.csv"]);
  });

  it("POST /api/backup/import восстанавливает портфели и выписки из полного файла", async () => {
    writePortfolio("default", { title: "Старый" } as Partial<PortfolioDocument>);
    writePortfolio("alpha", { title: "Альфа" } as Partial<PortfolioDocument>);
    fs.writeFileSync(path.join(STATEMENTS, "old.csv"), "old\n", "utf-8");

    const full = {
      formatVersion: 2,
      exportedAt: new Date().toISOString(),
      activePortfolioId: "default",
      portfolios: [
        {
          ...DEFAULT_DOCUMENT,
          id: "default",
          title: "Восстановленный",
          taxProfile: { annualIncome: 5_000_000, taxYear: 2027 },
        },
        { ...DEFAULT_DOCUMENT, id: "alpha", title: "Альфа (бэкап)" },
      ],
      statements: [{ fileName: "restored.csv", content: "r\n1\n" }],
    };

    const response = await postImport(
      jsonRequest("http://localhost/api/backup/import", "POST", full),
    );
    expect(response.status).toBe(200);
    const body = (await response.json()) as {
      ok: boolean;
      portfolios: number;
      statements: number;
    };
    expect(body).toMatchObject({ ok: true, portfolios: 2, statements: 1 });

    const restoredDefault = readJson(portfolioFile("default")) as {
      title?: string;
      taxProfile?: { annualIncome?: number };
    };
    expect(restoredDefault.title).toBe("Восстановленный");
    expect(restoredDefault.taxProfile?.annualIncome).toBe(5_000_000);
    expect(
      (readJson(portfolioFile("alpha")) as { title?: string }).title,
    ).toBe("Альфа (бэкап)");
    expect(statementNames()).toEqual(["restored.csv"]);
    expect(fs.readFileSync(path.join(STATEMENTS, "restored.csv"), "utf-8")).toBe(
      "r\n1\n",
    );
  });

  it("POST /api/backup/import отклоняет файл неполного формата", async () => {
    const response = await postImport(
      jsonRequest("http://localhost/api/backup/import", "POST", {
        formatVersion: 2,
        exportedAt: new Date().toISOString(),
      }),
    );
    expect(response.status).toBe(400);
  });
});
