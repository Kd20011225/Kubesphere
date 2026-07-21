// Generic list page for any namespaced resource kind: namespace filter,
// label selector, API-server pagination (continue tokens), row navigation.

import { useMemo, useState } from "react";
import { Link, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { useNamespaces, useResources } from "../api/hooks";
import { KINDS, type KubeObject } from "../types";
import { Empty, ErrorBox, Loading } from "../components/Feedback";

export default function ResourceList() {
  const { kind } = useParams<{ kind: string }>();
  const config = KINDS.find((k) => k.path === kind);
  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams();
  const namespace = searchParams.get("ns") ?? "";
  const labelSelector = searchParams.get("label") ?? "";
  const [tokenStack, setTokenStack] = useState<string[]>([]);
  const continueToken = tokenStack[tokenStack.length - 1];

  const namespaces = useNamespaces();
  const query = useResources(
    kind ?? "",
    {
      namespace: namespace || undefined,
      labelSelector: labelSelector || undefined,
      limit: 50,
      continueToken,
    },
    kind === "pods" || kind === "deployments",
  );

  const items = useMemo(() => query.data?.items ?? [], [query.data]);

  if (!config) return <ErrorBox error={new Error(`未知资源类型: ${kind}`)} />;

  return (
    <div>
      <div className="toolbar">
        <h2 style={{ margin: 0, marginRight: "auto" }}>{config.title}</h2>
        <select
          value={namespace}
          onChange={(e) => {
            setTokenStack([]);
            setSearchParams({ ns: e.target.value, label: labelSelector });
          }}
        >
          <option value="">全部命名空间</option>
          {(namespaces.data?.items ?? []).map((ns) => (
            <option key={ns.metadata.name} value={ns.metadata.name}>
              {ns.metadata.name}
            </option>
          ))}
        </select>
        <input
          placeholder="label selector, 如 app=web"
          defaultValue={labelSelector}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              setTokenStack([]);
              setSearchParams({ ns: namespace, label: (e.target as HTMLInputElement).value });
            }
          }}
        />
        <Link className="btn primary" to="/create">
          + 创建
        </Link>
      </div>

      <ErrorBox error={query.error} />
      {query.isLoading ? (
        <Loading />
      ) : items.length === 0 ? (
        <Empty>没有 {config.title} 资源</Empty>
      ) : (
        <div className="panel" style={{ padding: 0, overflowX: "auto" }}>
          <table className="data">
            <thead>
              <tr>
                <th>名称</th>
                {config.namespaced && <th>命名空间</th>}
                {config.columns.map((c) => (
                  <th key={c.header}>{c.header}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {items.map((obj: KubeObject) => (
                <tr
                  key={obj.metadata.uid ?? obj.metadata.name}
                  style={{ cursor: "pointer" }}
                  onClick={() =>
                    navigate(
                      `/r/${kind}/${obj.metadata.namespace ?? "_"}/${obj.metadata.name}`,
                    )
                  }
                >
                  <td>{obj.metadata.name}</td>
                  {config.namespaced && <td className="muted">{obj.metadata.namespace}</td>}
                  {config.columns.map((c) => (
                    <td key={c.header}>{c.render(obj)}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      <div className="row">
        <button
          className="btn"
          disabled={tokenStack.length === 0}
          onClick={() => setTokenStack((s) => s.slice(0, -1))}
        >
          ← 上一页
        </button>
        <button
          className="btn"
          disabled={!query.data?.continue_token}
          onClick={() =>
            query.data?.continue_token &&
            setTokenStack((s) => [...s, query.data!.continue_token!])
          }
        >
          下一页 →
        </button>
        {query.data?.remaining_item_count != null && (
          <span className="muted">剩余约 {query.data.remaining_item_count} 项</span>
        )}
      </div>
    </div>
  );
}
