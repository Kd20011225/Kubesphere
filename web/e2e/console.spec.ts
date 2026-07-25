// Full acceptance flow through the REAL UI (no mocks): the platform binary
// is already serving the console at E2E_BASE_URL against a kind cluster.
//
// create Deployment+Service -> observe rollout -> pods/events -> open a Pod,
// click 日志, assert the marker -> update image -> rollback -> delete BOTH.

import { expect, test } from "@playwright/test";
import { stringify } from "yaml";

const DEPLOY_NAME = "ui-e2e-flow";
// Fixed string the container prints to stdout on start; the 日志 tab must
// surface it. A unique suffix keeps the marker grep-friendly across runs.
const LOG_MARKER = "UI_E2E_LOG_MARKER";

// The Create page ships a Deployment+Service template; we overwrite the
// textarea with our own manifest so the run is isolated and deterministic.
// The container echoes LOG_MARKER then sleeps — it stays Running (no
// readinessProbe, so Running == Ready) and its log is assertable.
const DEPLOYMENT = stringify({
  apiVersion: "apps/v1",
  kind: "Deployment",
  metadata: { name: DEPLOY_NAME, namespace: "default", labels: { app: DEPLOY_NAME } },
  spec: {
    replicas: 2,
    selector: { matchLabels: { app: DEPLOY_NAME } },
    template: {
      metadata: { labels: { app: DEPLOY_NAME } },
      spec: {
        containers: [
          {
            name: "web",
            image: "nginx:1.26",
            ports: [{ containerPort: 80 }],
            command: ["sh", "-c", `echo ${LOG_MARKER}; sleep 3600`],
          },
        ],
      },
    },
  },
});
const SERVICE = stringify({
  apiVersion: "v1",
  kind: "Service",
  metadata: { name: DEPLOY_NAME, namespace: "default" },
  spec: { selector: { app: DEPLOY_NAME }, ports: [{ port: 80, targetPort: 80 }] },
});
const MANIFEST = DEPLOYMENT + "---\n" + SERVICE;

// Wait for the deployment rollout status line to reach the expected counts.
async function waitForRollout(page: import("@playwright/test").Page, ready: number, updated: number) {
  await expect(page.locator(".row", { hasText: "就绪" })).toContainText(
    `副本 ${ready}/${ready} 就绪`,
    { timeout: 60_000 },
  );
  await expect(page.locator(".row", { hasText: "就绪" })).toContainText(`已更新 ${updated}`);
}

// Delete a resource through its detail page (confirm dialog). Used for both
// the Service and the Deployment so nothing is left behind.
async function deleteViaUi(page: import("@playwright/test").Page, kind: string, name: string) {
  await page.goto(`/r/${kind}/default/${name}`);
  await expect(page.getByRole("button", { name: "删除" })).toBeVisible({ timeout: 15_000 });
  page.once("dialog", (d) => d.accept());
  await page.getByRole("button", { name: "删除" }).click();
  await expect(page).toHaveURL(new RegExp(`/r/${kind}$`));
}

test("create, rollout, logs, update, rollback, delete (Deployment + Service) through the UI", async ({
  page,
}) => {
  // 1. Overview renders the connectivity pill (UI -> API -> cluster).
  await page.goto("/");
  await expect(page.locator(".topbar .pill.ok")).toContainText("已连接");
  await expect(page.locator("text=单集群控制台")).toBeVisible();

  // 2. Create the Deployment+Service via the Create page (primary write path).
  await page.goto("/create");
  await page.locator("textarea.yaml").fill(MANIFEST);
  await page.getByRole("button", { name: "应用" }).click();
  await expect(page.locator("span.muted", { hasText: "已创建/更新" })).toBeVisible({
    timeout: 30_000,
  });

  // 3. Detail page: wait for the rollout to reach 2/2 ready, all updated.
  await page.goto(`/r/deployments/default/${DEPLOY_NAME}`);
  await waitForRollout(page, 2, 2);

  // 4. Pods list: filter to this deployment's pods via the label selector;
  //    two replicas must be visible (UI -> API watch).
  await page.goto("/r/pods");
  const labelInput = page.locator("input[placeholder*='label selector']");
  await labelInput.fill(`app=${DEPLOY_NAME}`);
  await labelInput.press("Enter");
  const podRows = page.locator("table.data tbody tr");
  await expect(podRows).toHaveCount(2, { timeout: 30_000 });

  // 5. Open the first Pod's detail, switch to the 日志 tab, and assert the
  //    container's marker is actually surfaced by the log stream.
  await podRows.first().click();
  await expect(page).toHaveURL(/\/r\/pods\/default\//);
  await page.getByRole("button", { name: "日志" }).click();
  await expect(page.locator("pre.logs")).toContainText(LOG_MARKER, { timeout: 30_000 });

  // 6. Events tab renders.
  await page.goto(`/r/deployments/default/${DEPLOY_NAME}`);
  await page.getByRole("button", { name: "事件" }).click();
  await expect(page.locator("table.data, .empty, .muted")).toBeVisible();

  // 7. Update the image to nginx:1.27 through the UI; watch the container
  //    pill flip to the new image, then the rollout complete.
  await page.getByRole("button", { name: "概览" }).click();
  const imageInput = page.locator("input[placeholder*='nginx']");
  await imageInput.fill("nginx:1.27");
  await page.getByRole("button", { name: "更新镜像" }).click();
  await expect(page.locator(".pill", { hasText: "nginx:1.27" })).toBeVisible({
    timeout: 60_000,
  });
  await waitForRollout(page, 2, 2);

  // 8. Roll back through the UI; the container pill returns to nginx:1.26.
  await page.getByRole("button", { name: "回滚到上一版本" }).click();
  await expect(page.locator(".pill", { hasText: "nginx:1.26" })).toBeVisible({
    timeout: 60_000,
  });

  // 9. Delete BOTH resources through the UI so nothing is left behind.
  await deleteViaUi(page, "services", DEPLOY_NAME);
  await deleteViaUi(page, "deployments", DEPLOY_NAME);
  // The deployments list must no longer show the object.
  await expect(page.locator("table.data tbody tr", { hasText: DEPLOY_NAME })).toHaveCount(0, {
    timeout: 30_000,
  });
});
