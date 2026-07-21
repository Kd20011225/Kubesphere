import { NavLink, Outlet } from "react-router-dom";
import { useState } from "react";
import { useCluster } from "../api/hooks";
import { KINDS } from "../types";

const GROUPS = ["工作负载", "网络", "存储与配置"] as const;

function ClusterPill() {
  const { data, isError } = useCluster();
  if (isError || !data) {
    return <span className="pill err">集群不可达</span>;
  }
  const state = data.connectivity.state;
  if (state === "connected") {
    return <span className="pill ok">已连接 {data.version ?? ""}</span>;
  }
  if (state === "connecting") return <span className="pill warn">连接中…</span>;
  return <span className="pill err">已断连</span>;
}

export default function Layout() {
  const [open, setOpen] = useState(false);
  return (
    <div className="app">
      <nav className={`sidebar${open ? " open" : ""}`}>
        <h1>K3s 平台</h1>
        <NavLink to="/" end onClick={() => setOpen(false)}>
          概览
        </NavLink>
        <NavLink to="/nodes" onClick={() => setOpen(false)}>
          节点
        </NavLink>
        <NavLink to="/namespaces" onClick={() => setOpen(false)}>
          命名空间
        </NavLink>
        {GROUPS.map((group) => (
          <div key={group}>
            <div className="group">{group}</div>
            {KINDS.filter((k) => k.group === group).map((k) => (
              <NavLink key={k.path} to={`/r/${k.path}`} onClick={() => setOpen(false)}>
                {k.title}
              </NavLink>
            ))}
            {group === "存储与配置" && (
              <NavLink to="/r/secrets" onClick={() => setOpen(false)}>
                Secrets
              </NavLink>
            )}
          </div>
        ))}
        <div className="group">操作</div>
        <NavLink to="/create" onClick={() => setOpen(false)}>
          创建资源 (YAML)
        </NavLink>
      </nav>
      <div className="main">
        <header className="topbar">
          <button className="menu-btn" onClick={() => setOpen(!open)} aria-label="菜单">
            ☰
          </button>
          <strong>单集群控制台</strong>
          <div className="spacer" />
          <ClusterPill />
        </header>
        <main className="content">
          <Outlet />
        </main>
      </div>
    </div>
  );
}
