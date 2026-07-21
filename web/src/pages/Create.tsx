// Create-from-YAML page: the console's primary write path. Ships a
// Deployment+Service template so the acceptance flow (create → rollout →
// logs → update → rollback → delete) starts here.

import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { useApplyYaml } from "../api/hooks";
import { ApiError } from "../api/client";
import { ErrorBox } from "../components/Feedback";

const TEMPLATE = `apiVersion: apps/v1
kind: Deployment
metadata:
  name: hello-web
  namespace: default
  labels:
    app: hello-web
spec:
  replicas: 2
  selector:
    matchLabels:
      app: hello-web
  template:
    metadata:
      labels:
        app: hello-web
    spec:
      containers:
        - name: web
          image: nginx:1.27
          ports:
            - containerPort: 80
          resources:
            requests:
              cpu: 50m
              memory: 64Mi
---
apiVersion: v1
kind: Service
metadata:
  name: hello-web
  namespace: default
spec:
  selector:
    app: hello-web
  ports:
    - port: 80
      targetPort: 80
`;

export default function Create() {
  const [yaml, setYaml] = useState(TEMPLATE);
  const [message, setMessage] = useState("");
  const apply = useApplyYaml();
  const navigate = useNavigate();

  const run = (dryRun: boolean) =>
    apply.mutate(
      { yaml, dryRun },
      {
        onSuccess: (results) => {
          const summary = results.map((r) => `${r.kind}/${r.name}`).join(", ");
          if (dryRun) {
            setMessage(`dry-run 校验通过: ${summary}`);
          } else {
            setMessage(`已创建/更新: ${summary} — 正在跳转…`);
            const first = results[0];
            const path =
              first.kind === "Deployment"
                ? `/r/deployments/${first.namespace ?? "default"}/${first.name}`
                : null;
            if (path) setTimeout(() => navigate(path), 600);
          }
        },
        onError: (e) =>
          setMessage(e instanceof ApiError ? `${e.code}: ${e.message}` : String(e)),
      },
    );

  return (
    <div>
      <h2 style={{ marginTop: 0 }}>创建资源 (YAML apply)</h2>
      <p className="muted">
        支持多文档 YAML,服务端执行 server-side apply(幂等)。默认模板为一个 Deployment +
        Service。
      </p>
      <div className="toolbar">
        <button className="btn primary" disabled={apply.isPending} onClick={() => run(false)}>
          应用
        </button>
        <button className="btn" disabled={apply.isPending} onClick={() => run(true)}>
          Dry-run 校验
        </button>
        <button className="btn" onClick={() => setYaml(TEMPLATE)}>
          重置模板
        </button>
        {message && <span className="muted">{message}</span>}
      </div>
      <ErrorBox error={apply.error} />
      <textarea
        className="yaml"
        value={yaml}
        onChange={(e) => setYaml(e.target.value)}
        spellCheck={false}
      />
    </div>
  );
}
