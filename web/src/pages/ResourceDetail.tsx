// Resource detail page: overview / YAML view+edit / events tabs, plus
// pod logs and deployment rollout actions (image update, rollback).

import { useEffect, useMemo, useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { stringify } from "yaml";
import {
  useApplyYaml,
  useDeleteResource,
  useEvents,
  usePodLog,
  useResource,
  useRollback,
  useUpdateImage,
} from "../api/hooks";
import { KINDS, age, podPhase, type KubeObject } from "../types";
import { Empty, ErrorBox, Loading, StatusPill } from "../components/Feedback";
import { ApiError } from "../api/client";

function toYaml(obj: KubeObject): string {
  // Strip server-managed noise for a clean editable manifest.
  const clone = JSON.parse(JSON.stringify(obj));
  if (clone.metadata) {
    delete clone.metadata.managedFields;
    delete clone.metadata.annotations?.["kubectl.kubernetes.io/last-applied-configuration"];
  }
  return stringify(clone);
}

function EventsTab({ ns, name }: { ns?: string; name: string }) {
  const events = useEvents(ns, name);
  if (events.isLoading) return <Loading />;
  // corev1 Event fields (type/reason/message/count/lastTimestamp) sit next
  // to metadata; they are not part of the generic KubeObject shape.
  const items = (events.data?.items ?? []) as any[];
  if (items.length === 0) return <Empty>暂无事件</Empty>;
  return (
    <table className="data">
      <thead>
        <tr>
          <th>类型</th>
          <th>原因</th>
          <th>消息</th>
          <th>次数</th>
          <th>时间</th>
        </tr>
      </thead>
      <tbody>
        {items.map((e) => (
          <tr key={e.metadata.uid}>
            <td>
              <StatusPill status={e.type === "Normal" ? "Ready" : "Warning"} />
              {` ${e.type}`}
            </td>
            <td>{e.reason}</td>
            <td style={{ whiteSpace: "normal" }}>{e.message}</td>
            <td>{e.count ?? 1}</td>
            <td>{age(e.lastTimestamp ?? e.metadata.creationTimestamp)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function LogsTab({ ns, name, obj }: { ns: string; name: string; obj: KubeObject }) {
  const containers: string[] = (obj.spec?.containers ?? []).map((c: any) => c.name);
  const [container, setContainer] = useState<string | undefined>(containers[0]);
  const log = usePodLog(ns, name, container);
  return (
    <div>
      {containers.length > 1 && (
        <div className="toolbar">
          <select value={container} onChange={(e) => setContainer(e.target.value)}>
            {containers.map((c) => (
              <option key={c} value={c}>
                {c}
              </option>
            ))}
          </select>
        </div>
      )}
      <ErrorBox error={log.error} />
      {log.isLoading ? <Loading /> : <pre className="logs">{log.data || "(空日志)"}</pre>}
    </div>
  );
}

function YamlTab({ obj }: { obj: KubeObject }) {
  const original = useMemo(() => toYaml(obj), [obj]);
  const [text, setText] = useState(original);
  const [result, setResult] = useState<string>("");
  const apply = useApplyYaml();
  useEffect(() => setText(original), [original]);

  const run = (dryRun: boolean) =>
    apply.mutate(
      { yaml: text, dryRun },
      {
        onSuccess: (r) =>
          setResult(
            `${dryRun ? "[dry-run] " : ""}已应用: ${r.map((x) => `${x.kind}/${x.name}`).join(", ")}`,
          ),
        onError: (e) =>
          setResult(e instanceof ApiError ? `${e.code}: ${e.message}` : String(e)),
      },
    );

  return (
    <div>
      <div className="toolbar">
        <button className="btn primary" disabled={apply.isPending} onClick={() => run(false)}>
          应用 (server-side apply)
        </button>
        <button className="btn" disabled={apply.isPending} onClick={() => run(true)}>
          Dry-run 校验
        </button>
        <button className="btn" onClick={() => setText(original)}>
          还原
        </button>
        {result && <span className="muted">{result}</span>}
      </div>
      <textarea
        className="yaml"
        value={text}
        onChange={(e) => setText(e.target.value)}
        spellCheck={false}
      />
    </div>
  );
}

function DeploymentActions({ obj }: { obj: KubeObject }) {
  const ns = obj.metadata.namespace!;
  const name = obj.metadata.name;
  const containers: Array<{ name: string; image: string }> =
    obj.spec?.template?.spec?.containers ?? [];
  const [image, setImage] = useState("");
  const updateImage = useUpdateImage(ns, name);
  const rollback = useRollback(ns, name);
  const status = obj.status ?? {};
  return (
    <div className="panel">
      <h2>Rollout</h2>
      <div className="row">
        <StatusPill
          status={
            (status.readyReplicas ?? 0) >= (obj.spec?.replicas ?? 1) &&
            status.updatedReplicas === status.replicas
              ? "Ready"
              : "Pending"
          }
        />
        <span>
          副本 {status.readyReplicas ?? 0}/{obj.spec?.replicas ?? 0} 就绪 · 已更新{" "}
          {status.updatedReplicas ?? 0} · 可用 {status.availableReplicas ?? 0}
        </span>
      </div>
      <div className="toolbar mt">
        <select
          value=""
          onChange={(e) => e.target.value && setImage(e.target.value)}
          style={{ display: "none" }}
        />
        {containers.map((c) => (
          <span key={c.name} className="pill">
            {c.name}: {c.image}
          </span>
        ))}
      </div>
      <div className="toolbar">
        <input
          placeholder="新镜像, 如 nginx:1.27"
          value={image}
          onChange={(e) => setImage(e.target.value)}
        />
        <button
          className="btn primary"
          disabled={!image || updateImage.isPending}
          onClick={() => updateImage.mutate({ image })}
        >
          更新镜像
        </button>
        <button
          className="btn"
          disabled={rollback.isPending}
          onClick={() => rollback.mutate()}
        >
          回滚到上一版本
        </button>
      </div>
      <ErrorBox error={updateImage.error ?? rollback.error} />
      {(updateImage.isSuccess || rollback.isSuccess) && (
        <div className="muted">已提交,rollout 进行中…(下方副本状态每 3s 刷新)</div>
      )}
    </div>
  );
}

export default function ResourceDetail() {
  const { kind, ns, name } = useParams<{ kind: string; ns: string; name: string }>();
  const navigate = useNavigate();
  const config = KINDS.find((k) => k.path === kind);
  const isPod = kind === "pods";
  const isDeployment = kind === "deployments";
  const query = useResource(kind!, ns!, name!);
  const del = useDeleteResource(kind!);
  const [tab, setTab] = useState<"overview" | "yaml" | "events" | "logs">("overview");

  if (!config) return <ErrorBox error={new Error(`未知资源类型: ${kind}`)} />;
  if (query.isLoading) return <Loading />;
  if (query.isError) return <ErrorBox error={query.error} />;
  const obj = query.data!;
  const meta = obj.metadata;

  return (
    <div>
      <div className="toolbar">
        <h2 style={{ margin: 0 }}>
          {config.title.slice(0, -1)} / {meta.name}
        </h2>
        {isPod && <StatusPill status={podPhase(obj)} />}
        <div className="spacer" style={{ flex: 1 }} />
        <button
          className="btn danger"
          disabled={del.isPending}
          onClick={() => {
            if (window.confirm(`删除 ${kind}/${meta.name}?`)) {
              del.mutate(
                { ns: meta.namespace ?? "", name: meta.name },
                { onSuccess: () => navigate(`/r/${kind}`) },
              );
            }
          }}
        >
          删除
        </button>
      </div>
      <ErrorBox error={del.error} />

      {isDeployment && <DeploymentActions obj={obj} />}

      <div className="tabs">
        <button className={tab === "overview" ? "active" : ""} onClick={() => setTab("overview")}>
          概览
        </button>
        <button className={tab === "yaml" ? "active" : ""} onClick={() => setTab("yaml")}>
          YAML
        </button>
        <button className={tab === "events" ? "active" : ""} onClick={() => setTab("events")}>
          事件
        </button>
        {isPod && (
          <button className={tab === "logs" ? "active" : ""} onClick={() => setTab("logs")}>
            日志
          </button>
        )}
      </div>

      {tab === "overview" && (
        <div className="panel">
          <dl className="kv">
            <dt>命名空间</dt>
            <dd>{meta.namespace ?? "-"}</dd>
            <dt>创建时间</dt>
            <dd>{meta.creationTimestamp ?? "-"}</dd>
            <dt>resourceVersion</dt>
            <dd>{meta.resourceVersion ?? "-"}</dd>
            <dt>标签</dt>
            <dd>
              {Object.entries(meta.labels ?? {})
                .map(([k, v]) => `${k}=${v}`)
                .join(", ") || "-"}
            </dd>
            {isPod && (
              <>
                <dt>节点</dt>
                <dd>{obj.spec?.nodeName ?? "-"}</dd>
                <dt>容器</dt>
                <dd>
                  {(obj.spec?.containers ?? [])
                    .map((c: any) => `${c.name} (${c.image})`)
                    .join(", ")}
                </dd>
                <dt>重启次数</dt>
                <dd>
                  {(obj.status?.containerStatuses ?? [])
                    .map((s: any) => `${s.name}: ${s.restartCount}`)
                    .join(", ") || "-"}
                </dd>
              </>
            )}
          </dl>
        </div>
      )}
      {tab === "yaml" && <YamlTab obj={obj} />}
      {tab === "events" && <EventsTab ns={meta.namespace} name={meta.name} />}
      {tab === "logs" && isPod && <LogsTab ns={meta.namespace!} name={meta.name} obj={obj} />}
    </div>
  );
}
