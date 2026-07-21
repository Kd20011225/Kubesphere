import type { ReactNode } from "react";
import { ApiError } from "../api/client";

export function ErrorBox({ error }: { error: unknown }) {
  if (!error) return null;
  const code = error instanceof ApiError ? error.code : "ERROR";
  const message = error instanceof Error ? error.message : String(error);
  return (
    <div className="error-box">
      <code>{code}</code> — {message}
    </div>
  );
}

export function Loading() {
  return <div className="muted">加载中…</div>;
}

export function Empty({ children }: { children: ReactNode }) {
  return <div className="muted" style={{ padding: "24px 0", textAlign: "center" }}>{children}</div>;
}

export function StatusPill({ status }: { status: string }) {
  const cls =
    status === "Running" || status === "Active" || status === "Ready" || status === "True"
      ? "ok"
      : status === "Pending" || status === "ContainerCreating" || status === "Unknown"
        ? "warn"
        : "err";
  return <span className={`pill ${cls}`}>{status}</span>;
}
