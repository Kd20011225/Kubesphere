// Secrets list: keys only, never values. Revealing a value is an explicit,
// audited action (SelfSubjectAccessReview + audit event on the server).

import { useState } from "react";
import { useNamespaces, useRevealSecret, useSecrets } from "../api/hooks";
import type { SecretSummary } from "../types";
import { Empty, ErrorBox, Loading } from "../components/Feedback";

function RevealPanel({ ns, name, onClose }: { ns: string; name: string; onClose: () => void }) {
  const reveal = useRevealSecret(ns, name);
  const [values, setValues] = useState<Record<string, string> | null>(null);
  return (
    <div className="panel">
      <h2>
        显式读取 {ns}/{name}
      </h2>
      <p className="muted">
        此操作会在服务端执行权限检查(SelfSubjectAccessReview)并产生审计事件。
      </p>
      {!values && (
        <button
          className="btn primary"
          disabled={reveal.isPending}
          onClick={() =>
            reveal.mutate(undefined, {
              onSuccess: setValues,
            })
          }
        >
          确认读取全部键
        </button>
      )}
      <ErrorBox error={reveal.error} />
      {values && (
        <>
          <pre className="yaml">
            {Object.entries(values)
              .map(([k, v]) => `${k}: ${v}`)
              .join("\n")}
          </pre>
          <button className="btn mt" onClick={onClose}>
            关闭
          </button>
        </>
      )}
    </div>
  );
}

export default function Secrets() {
  const [namespace, setNamespace] = useState("");
  const namespaces = useNamespaces();
  const secrets = useSecrets({ namespace: namespace || undefined });
  const [revealing, setRevealing] = useState<SecretSummary | null>(null);

  if (secrets.isLoading) return <Loading />;
  const items = secrets.data?.items ?? [];

  return (
    <div>
      <div className="toolbar">
        <h2 style={{ margin: 0, marginRight: "auto" }}>Secrets</h2>
        <select value={namespace} onChange={(e) => setNamespace(e.target.value)}>
          <option value="">全部命名空间</option>
          {(namespaces.data?.items ?? []).map((ns) => (
            <option key={ns.metadata.name} value={ns.metadata.name}>
              {ns.metadata.name}
            </option>
          ))}
        </select>
      </div>
      <p className="muted">
        默认仅显示键名与元数据;值只能通过显式读取获取(服务端权限检查 + 审计)。
      </p>
      <ErrorBox error={secrets.error} />
      {revealing && (
        <RevealPanel
          ns={revealing.namespace}
          name={revealing.name}
          onClose={() => setRevealing(null)}
        />
      )}
      {items.length === 0 ? (
        <Empty>没有 Secret</Empty>
      ) : (
        <div className="panel" style={{ padding: 0 }}>
          <table className="data">
            <thead>
              <tr>
                <th>名称</th>
                <th>命名空间</th>
                <th>类型</th>
                <th>键</th>
                <th></th>
              </tr>
            </thead>
            <tbody>
              {items.map((s) => (
                <tr key={`${s.namespace}/${s.name}`}>
                  <td>{s.name}</td>
                  <td className="muted">{s.namespace}</td>
                  <td>{s.type ?? "-"}</td>
                  <td>{s.keys.join(", ") || "-"}</td>
                  <td>
                    <button className="btn" onClick={() => setRevealing(s)}>
                      显式读取
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
