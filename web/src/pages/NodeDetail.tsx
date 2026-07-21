import { useParams } from "react-router-dom";
import { useNode } from "../api/hooks";
import { age, podPhase, podReady } from "../types";
import { Empty, ErrorBox, Loading, StatusPill } from "../components/Feedback";
import { nodeReady } from "./Nodes";

export default function NodeDetail() {
  const { name } = useParams<{ name: string }>();
  const query = useNode(name!);
  if (query.isLoading) return <Loading />;
  if (query.isError) return <ErrorBox error={query.error} />;
  const { node, pods } = query.data!;
  const info = node.status?.nodeInfo ?? {};

  return (
    <div>
      <h2 style={{ marginTop: 0 }}>
        节点 / {node.metadata.name} <StatusPill status={nodeReady(node)} />
      </h2>
      <div className="panel">
        <h2>信息</h2>
        <dl className="kv">
          <dt>Kubelet</dt>
          <dd>{info.kubeletVersion ?? "-"}</dd>
          <dt>容器运行时</dt>
          <dd>{info.containerRuntimeVersion ?? "-"}</dd>
          <dt>OS / 内核</dt>
          <dd>
            {info.osImage ?? "-"} / {info.kernelVersion ?? "-"}
          </dd>
          <dt>架构</dt>
          <dd>{info.architecture ?? "-"}</dd>
          <dt>容量 CPU / 内存 / Pods</dt>
          <dd>
            {node.status?.capacity?.cpu ?? "-"} / {node.status?.capacity?.memory ?? "-"} /{" "}
            {node.status?.capacity?.pods ?? "-"}
          </dd>
          <dt>可分配 CPU / 内存</dt>
          <dd>
            {node.status?.allocatable?.cpu ?? "-"} / {node.status?.allocatable?.memory ?? "-"}
          </dd>
          <dt>内部 IP</dt>
          <dd>
            {(node.status?.addresses ?? []).find((a: any) => a.type === "InternalIP")?.address ??
              "-"}
          </dd>
          <dt>标签</dt>
          <dd>
            {Object.entries(node.metadata.labels ?? {})
              .map(([k, v]) => `${k}=${v}`)
              .join(", ") || "-"}
          </dd>
          <dt>Taints</dt>
          <dd>
            {(node.spec?.taints ?? [])
              .map((t: any) => `${t.key}=${t.value ?? ""}:${t.effect}`)
              .join(", ") || "无"}
          </dd>
        </dl>
      </div>

      <div className="panel">
        <h2>Conditions</h2>
        <table className="data">
          <thead>
            <tr>
              <th>类型</th>
              <th>状态</th>
              <th>原因</th>
              <th>消息</th>
              <th>时间</th>
            </tr>
          </thead>
          <tbody>
            {(node.status?.conditions ?? []).map((c: any) => (
              <tr key={c.type}>
                <td>{c.type}</td>
                <td>{c.status}</td>
                <td>{c.reason ?? "-"}</td>
                <td style={{ whiteSpace: "normal" }}>{c.message ?? "-"}</td>
                <td>{age(c.lastTransitionTime)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <div className="panel">
        <h2>节点上的 Pods({pods.length})</h2>
        {pods.length === 0 ? (
          <Empty>此节点上没有 Pod</Empty>
        ) : (
          <table className="data">
            <thead>
              <tr>
                <th>名称</th>
                <th>命名空间</th>
                <th>就绪</th>
                <th>状态</th>
              </tr>
            </thead>
            <tbody>
              {pods.map((p) => (
                <tr key={p.metadata.uid}>
                  <td>{p.metadata.name}</td>
                  <td className="muted">{p.metadata.namespace}</td>
                  <td>{podReady(p)}</td>
                  <td>
                    <StatusPill status={podPhase(p)} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}
