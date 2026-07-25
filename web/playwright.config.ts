import { defineConfig, devices } from "@playwright/test";

/**
 * End-to-end tests drive the REAL UI served by the platform binary against a
 * real kind cluster (scripts/e2e-kind.sh launches the platform on
 * http://127.0.0.1:8080 before invoking these). No mocks: every action goes
 * UI -> API -> Kubernetes -> watch.
 */
export default defineConfig({
  testDir: "./e2e",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  reporter: "list",
  timeout: 60_000,
  expect: { timeout: 20_000 },
  use: {
    baseURL: process.env.E2E_BASE_URL ?? "http://127.0.0.1:8080",
    actionTimeout: 15_000,
    // The console renders the cluster live; wait for network-idle on the
    // first load of each page.
    navigationTimeout: 30_000,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  projects: [
    { name: "chromium", use: { ...devices["Desktop Chrome"] } },
  ],
  // The platform is already running (launched by the e2e script); Playwright
  // does not start a webServer here.
});
