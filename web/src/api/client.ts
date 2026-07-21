// API client: uniform error envelope handling, list envelope, and all
// endpoint helpers the console uses. Every error thrown here carries the
// platform's `{code, message}` envelope — pages render it verbatim.

import type { ErrorEnvelope, ListEnvelope } from "../types";

export class ApiError extends Error {
  code: string;
  status: number;
  constructor(status: number, envelope: ErrorEnvelope) {
    super(envelope.message);
    this.code = envelope.code;
    this.status = status;
  }
}

async function parseError(resp: Response): Promise<ApiError> {
  try {
    const envelope = (await resp.json()) as ErrorEnvelope;
    return new ApiError(resp.status, envelope);
  } catch {
    return new ApiError(resp.status, {
      code: "HTTP_" + resp.status,
      message: resp.statusText || "request failed",
    });
  }
}

export interface ListParams {
  namespace?: string;
  labelSelector?: string;
  fieldSelector?: string;
  limit?: number;
  continueToken?: string;
}

function qs(params: Record<string, string | number | undefined>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined && value !== "") search.set(key, String(value));
  }
  const s = search.toString();
  return s ? `?${s}` : "";
}

async function request<T>(
  method: string,
  path: string,
  body?: unknown,
  contentType = "application/json",
): Promise<T> {
  const resp = await fetch(path, {
    method,
    headers: body !== undefined ? { "content-type": contentType } : undefined,
    body: body === undefined ? undefined : contentType === "application/json" ? JSON.stringify(body) : (body as string),
  });
  if (!resp.ok) throw await parseError(resp);
  if (resp.status === 204) return undefined as T;
  const text = await resp.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

const API = "/api/v1/kubernetes";

export const api = {
  get: <T>(path: string) => request<T>("GET", path),
  post: <T>(path: string, body: unknown) => request<T>("POST", path, body),
  put: <T>(path: string, body: unknown) => request<T>("PUT", path, body),
  patch: <T>(path: string, body: unknown) => request<T>("PATCH", path, body),
  del: <T>(path: string) => request<T>("DELETE", path),

  list: <T>(kind: string, params: ListParams = {}) =>
    request<ListEnvelope<T>>(
      "GET",
      `${API}/${kind}${qs({
        namespace: params.namespace,
        label_selector: params.labelSelector,
        field_selector: params.fieldSelector,
        limit: params.limit,
        continue: params.continueToken,
      })}`,
    ),

  apply: (yaml: string, dryRun = false) =>
    request<Array<{ kind: string; namespace?: string; name: string; applied: boolean }>>(
      "POST",
      `${API}/apply${dryRun ? "?dry_run=All" : ""}`,
      yaml,
      "application/yaml",
    ),

  podLog: (ns: string, name: string, container?: string, tailLines = 500) =>
    fetch(
      `${API}/pods/${ns}/${name}/log${qs({ container, tail_lines: tailLines })}`,
    ).then(async (resp) => {
      if (!resp.ok) throw await parseError(resp);
      return resp.text();
    }),

  events: (namespace?: string, involvedObject?: string) =>
    request<ListEnvelope<import("../types").KubeObject>>(
      "GET",
      `${API}/events${qs({ namespace, involved_object: involvedObject, limit: 100 })}`,
    ),
};
