// Supply-chain audit gate for the web console dependency tree.
//
// `npm audit` reports high/critical advisories; this script fails the build on
// any that are NOT on the audited-exceptions allowlist below. Each exception is
// a documented, assessed advisory with a stated reason and the compensating
// control that mitigates it. The allowlist is intentionally small and must be
// re-evaluated whenever a package is bumped.
//
// Run: `npm run audit` (CI: frontend job).

import { spawnSync } from "node:child_process";

// Advisory IDs (GHSA-...) that are accepted with a documented rationale.
// Format: { id, reason }
const AUDITED_EXCEPTIONS = [
  {
    id: "GHSA-qwww-vcr4-c8h2",
    reason:
      "react-router RSC-mode CSRF bypass. We run a client-rendered SPA (no React Server Components), so the RSC action-execution path is not exercised. L7 adds a double-submit CSRF token on all mutating requests, which mitigates CSRF independently. Re-evaluate when react-router ships a fixed 7.x or we move to 8.x.",
  },
];

function runAudit() {
  // --json gives machine-readable output; --omit=dev scopes to the shipped tree.
  // npm audit exits non-zero on findings (expected); we capture stdout and parse
  // regardless of exit status.
  const res = spawnSync("npm", ["audit", "--omit=dev", "--json"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
  });
  if (res.error) throw res.error;
  if (!res.stdout) {
    throw new Error("npm audit produced no output");
  }
  return JSON.parse(res.stdout);
}

function main() {
  const report = runAudit();
  const allowed = new Set(AUDITED_EXCEPTIONS.map((e) => e.id));
  const findings = Object.values(report.vulnerabilities || {});

  // Collect advisories across all findings at high/critical severity.
  const blocking = [];
  for (const f of findings) {
    const sev = f.severity;
    if (sev !== "high" && sev !== "critical") continue;
    for (const via of f.via || []) {
      // `via` is either a string (transitive cause, no advisory of its own)
      // or an object { source, url, title, ... }. The advisory id is the
      // GHSA-... segment of the url (or the source field).
      let ghsa = null;
      let title = f.name;
      if (typeof via === "object") {
        title = via.title || f.name;
        const url = via.url || via.source || "";
        const m = /GHSA-[a-z0-9-]+/i.exec(url);
        ghsa = m ? m[0] : url;
      }
      // Skip transitive causes with no advisory of their own (they are the
      // symptom of another finding we already surface separately).
      if (!ghsa) continue;
      if (allowed.has(ghsa)) continue;
      blocking.push({ name: f.name, severity: sev, advisory: ghsa, title });
    }
  }

  if (blocking.length === 0) {
    const total = findings.length;
    console.log(
      `npm audit: OK (${total} findings, all high/critical on the audited-exceptions allowlist)`,
    );
    console.log(
      "Audited exceptions:\n" +
        AUDITED_EXCEPTIONS.map((e) => `  - ${e.id}: ${e.reason}`).join("\n"),
    );
    return;
  }

  console.error("npm audit: FAIL — unmitigated high/critical findings:");
  for (const b of blocking) {
    console.error(`  - ${b.name} [${b.severity}] ${b.advisory}: ${b.title}`);
  }
  console.error(
    "\nTo accept a finding, add it to AUDITED_EXCEPTIONS in web/scripts/audit.mjs with a rationale + compensating control.",
  );
  process.exit(1);
}

main();
