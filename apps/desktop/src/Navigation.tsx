import { useEffect, useRef, useState } from "react";
import type { Kind, Status } from "./api";
import { Icon, type IconName } from "./ui";

export type NavigationPage =
  "overview" | Kind | "agents" | "sync" | "api" | "runtime";
export type NavigationMode = "full" | "icons" | "floating";
export type OptionalModule = "task" | "session";
export const NAVIGATION_KEY = "continuo.navigation.v1";
export const MODULES: {
  kind: Kind;
  label: string;
  description: string;
  optional?: OptionalModule;
}[] = [
  {
    kind: "preset",
    label: "预设",
    description: "组合身份、提示词与所需资源。",
  },
  {
    kind: "identity",
    label: "身份",
    description: "管理角色、常驻提示词与按需资料。",
  },
  {
    kind: "workspace",
    label: "工作区",
    description: "组织工作区指引、项目引用与资源。",
  },
  {
    kind: "capability",
    label: "SKILL",
    description: "管理完整技能包与 agent 安装。",
  },
  { kind: "mcp", label: "MCP", description: "管理工具连接与 agent 安装。" },
  {
    kind: "task",
    label: "任务",
    description: "记录目标、进展与工作接续。",
    optional: "task",
  },
  {
    kind: "session",
    label: "会话",
    description: "管理会话引用与接续材料。",
    optional: "session",
  },
];
export interface NavigationPreferences {
  mode: NavigationMode;
  optional: Record<OptionalModule, boolean>;
  position: { x: number; y: number };
}
const defaults: NavigationPreferences = {
  mode: "full",
  optional: { task: false, session: false },
  position: { x: 0, y: 0.78 },
};
const clamp = (n: number, min: number, max: number) =>
  Math.max(min, Math.min(max, n));
function load(): NavigationPreferences {
  try {
    const v = JSON.parse(localStorage.getItem(NAVIGATION_KEY) ?? "null");
    const coordinate = (key: "x" | "y") =>
      typeof v?.position?.[key] === "number" && Number.isFinite(v.position[key])
        ? clamp(v.position[key], 0, 1)
        : defaults.position[key];
    return {
      mode: ["full", "icons", "floating"].includes(v?.mode) ? v.mode : "full",
      optional: {
        task: v?.optional?.task === true,
        session: v?.optional?.session === true,
      },
      position: { x: coordinate("x"), y: coordinate("y") },
    };
  } catch {
    return {
      ...defaults,
      optional: { ...defaults.optional },
      position: { ...defaults.position },
    };
  }
}
export function useNavigationPreferences() {
  const [preferences, setPreferences] = useState<NavigationPreferences>(load);
  useEffect(() => {
    try {
      localStorage.setItem(NAVIGATION_KEY, JSON.stringify(preferences));
    } catch {
      /* Navigation stays usable when local storage is unavailable. */
    }
  }, [preferences]);
  return { preferences, setPreferences };
}
interface Props {
  page: NavigationPage;
  status: Status | null;
  connected: boolean;
  app: boolean;
  busy: boolean;
  preferences: NavigationPreferences;
  onMode: (mode: NavigationMode) => void;
  onPosition: (position: { x: number; y: number }) => void;
  onOptional: (kind: OptionalModule, enabled: boolean) => Promise<boolean>;
  onNavigate: (page: NavigationPage) => Promise<boolean>;
}

export function AppNavigation(props: Props) {
  const { preferences } = props;
  const [menu, setMenu] = useState(false),
    [settings, setSettings] = useState(false),
    [optionalBusy, setOptionalBusy] = useState(false),
    [viewport, setViewport] = useState({
      width: window.innerWidth,
      height: window.innerHeight,
    }),
    [dragPosition, setDragPosition] = useState<{ x: number; y: number } | null>(
      null,
    );
  const ball = useRef<HTMLButtonElement>(null),
    popup = useRef<HTMLDivElement>(null),
    dialog = useRef<HTMLDialogElement>(null),
    drag = useRef<{
      x: number;
      y: number;
      left: number;
      top: number;
      pointer: number;
    } | null>(null),
    dragged = useRef(false);
  const ballSize = 48,
    margin = 12,
    travelX = Math.max(0, viewport.width - ballSize - margin * 2),
    travelY = Math.max(0, viewport.height - ballSize - margin * 2),
    position = dragPosition ?? {
      x: margin + preferences.position.x * travelX,
      y: margin + preferences.position.y * travelY,
    },
    panelWidth = Math.min(304, viewport.width - margin * 2),
    panelHeight = Math.min(660, viewport.height - margin * 2),
    panelLeft = clamp(
      position.x + ballSize + 12 + panelWidth <= viewport.width - margin
        ? position.x + ballSize + 12
        : position.x - panelWidth - 12,
      margin,
      Math.max(margin, viewport.width - panelWidth - margin),
    ),
    panelTop = clamp(
      position.y - 120,
      margin,
      Math.max(margin, viewport.height - panelHeight - margin),
    ),
    primary = MODULES.filter((m) => !m.optional),
    optional = MODULES.filter(
      (m) => m.optional && preferences.optional[m.optional],
    ),
    active = MODULES.find((m) => m.kind === props.page);
  useEffect(() => {
    const resize = () =>
      setViewport({ width: window.innerWidth, height: window.innerHeight });
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, []);
  useEffect(() => {
    setMenu(false);
  }, [preferences.mode]);
  useEffect(() => {
    if (!menu) return;
    (
      popup.current?.querySelector<HTMLElement>('[aria-current="page"]') ??
      popup.current?.querySelector<HTMLElement>(".app-nav button")
    )?.focus();
    const outside = (e: PointerEvent) => {
      if (
        e.target instanceof Node &&
        !popup.current?.contains(e.target) &&
        !ball.current?.contains(e.target)
      )
        setMenu(false);
    };
    const escape = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !document.querySelector("dialog[open]")) {
        e.preventDefault();
        setMenu(false);
        ball.current?.focus();
      }
    };
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", escape);
    };
  }, [menu, settings]);
  useEffect(() => {
    if (!settings || !dialog.current) return;
    const prior = document.activeElement,
      node = dialog.current;
    if (typeof node.showModal === "function") node.showModal();
    else node.setAttribute("open", "");
    node
      .querySelector<HTMLElement>('button[aria-label="关闭导航设置"]')
      ?.focus();
    return () => {
      if (typeof node.close === "function") node.close();
      else node.removeAttribute("open");
      if (prior instanceof HTMLElement && prior.isConnected) prior.focus();
      else ball.current?.focus();
    };
  }, [settings]);
  async function navigate(page: NavigationPage) {
    if (await props.onNavigate(page)) {
      setMenu(false);
      ball.current?.focus();
    }
  }
  function configure() {
    setMenu(false);
    setSettings(true);
  }
  async function optionalChange(kind: OptionalModule, enabled: boolean) {
    if (optionalBusy || props.busy) return;
    setOptionalBusy(true);
    try {
      await props.onOptional(kind, enabled);
    } finally {
      setOptionalBusy(false);
    }
  }
  function changeMode(mode: NavigationMode) {
    setMenu(false);
    props.onMode(mode);
  }
  function item(
    page: NavigationPage,
    label: string,
    icon: IconName,
    count?: number,
  ) {
    return (
      <button
        key={page}
        title={label}
        disabled={props.busy}
        className={props.page === page ? "active" : ""}
        aria-current={props.page === page ? "page" : undefined}
        onClick={() => void navigate(page)}
      >
        <Icon name={icon} />
        <span className="nav-item-label">{label}</span>
        {count !== undefined && <i>{count}</i>}
      </button>
    );
  }
  const navigation = (
    <nav className="app-nav" aria-label="主导航">
      <p className="nav-label">配置与资源</p>
      {primary.map((m) =>
        item(m.kind, m.label, m.kind as IconName, props.status?.counts[m.kind]),
      )}
      {!!optional.length && <p className="nav-label">可选功能</p>}
      {optional.map((m) =>
        item(m.kind, m.label, m.kind as IconName, props.status?.counts[m.kind]),
      )}
      <p className="nav-label">设置</p>
      {item("agents", "Agent 配置", "agents")}
      {item("sync", "跨设备同步", "sync")}
      <details className="developer-nav">
        <summary title="开发工具">
          <Icon name="api" size={16} />
          <span className="nav-item-label">开发工具</span>
        </summary>
        {item("runtime", "受管运行", "runtime")}
        {item("api", "接口控制台", "api")}
      </details>
    </nav>
  );
  const brand = (
    <a
      className="brand"
      href="#"
      aria-label="Continuo 概览"
      title="概览"
      onClick={(e) => {
        e.preventDefault();
        void navigate("overview");
      }}
    >
      <svg width="30" height="30" viewBox="0 0 30 30" aria-hidden="true">
        <path
          d="M23 8a10 10 0 1 0 0 14M7 8a10 10 0 0 1 0 14"
          fill="none"
          stroke="currentColor"
          strokeWidth="2.5"
          strokeLinecap="round"
        />
      </svg>
      <span>
        Continuo<small>Workspace</small>
      </span>
    </a>
  );
  return (
    <>
      {preferences.mode !== "floating" ? (
        <aside
          className={`sidebar navigation-${preferences.mode}`}
          aria-label={preferences.mode === "icons" ? "图标侧栏" : "完整侧栏"}
        >
          {brand}
          <div className="workspace">
            <span className="dot" />
            <div>
              工作空间
              <small>
                {props.connected
                  ? `${props.app ? "App" : "Web"} · 已连接核心`
                  : "等待连接"}
              </small>
            </div>
          </div>
          {navigation}
          <div className="navigation-footer">
            <div className="sidebar-foot">
              <span className="sidebar-version">
                Continuo <small>0.7.0</small>
              </span>
              <span className="local-badge">
                <span className="dot" />
                {props.app ? "App" : "Web"}
              </span>
            </div>
            <div className="navigation-controls">
              <button
                className="icon-button"
                aria-label={
                  preferences.mode === "full" ? "收起侧边栏" : "展开侧边栏"
                }
                title={
                  preferences.mode === "full" ? "收起侧边栏" : "展开侧边栏"
                }
                onClick={() =>
                  changeMode(preferences.mode === "full" ? "icons" : "full")
                }
              >
                <span
                  className={
                    preferences.mode === "full" ? "nav-collapse-icon" : ""
                  }
                >
                  <Icon name="arrow" size={17} />
                </span>
              </button>
              <button
                className="icon-button"
                aria-label="切换悬浮球"
                title="悬浮球模式"
                onClick={() => changeMode("floating")}
              >
                <Icon name="floating" size={17} />
              </button>
              <button
                className="icon-button"
                aria-label="导航设置"
                title="导航设置"
                onClick={configure}
              >
                <Icon name="settings" size={17} />
              </button>
            </div>
          </div>
        </aside>
      ) : (
        <>
          <button
            ref={ball}
            className={`navigation-ball ${dragPosition ? "dragging" : ""}`}
            style={{ left: position.x, top: position.y }}
            aria-label={menu ? "关闭快捷导航" : "打开快捷导航"}
            title="快捷导航 · 可拖动"
            aria-haspopup="dialog"
            aria-expanded={menu}
            aria-controls={menu ? "continuo-quick-navigation" : undefined}
            onClick={() => {
              if (dragged.current) {
                dragged.current = false;
                return;
              }
              setMenu((v) => !v);
            }}
            onPointerDown={(e) => {
              if (e.button !== 0) return;
              drag.current = {
                x: e.clientX,
                y: e.clientY,
                left: position.x,
                top: position.y,
                pointer: e.pointerId,
              };
              dragged.current = false;
              e.currentTarget.setPointerCapture?.(e.pointerId);
            }}
            onPointerMove={(e) => {
              const d = drag.current;
              if (!d || d.pointer !== e.pointerId) return;
              const dx = e.clientX - d.x,
                dy = e.clientY - d.y;
              if (Math.hypot(dx, dy) > 4) {
                dragged.current = true;
                setMenu(false);
              }
              if (dragged.current) {
                e.preventDefault();
                setDragPosition({
                  x: clamp(d.left + dx, margin, margin + travelX),
                  y: clamp(d.top + dy, margin, margin + travelY),
                });
              }
            }}
            onPointerUp={(e) => {
              const d = drag.current;
              if (!d || d.pointer !== e.pointerId) return;
              if (dragged.current) {
                const x = clamp(
                    d.left + e.clientX - d.x,
                    margin,
                    margin + travelX,
                  ),
                  y = clamp(d.top + e.clientY - d.y, margin, margin + travelY);
                props.onPosition({
                  x: travelX ? (x - margin) / travelX : 0,
                  y: travelY ? (y - margin) / travelY : 0,
                });
              }
              drag.current = null;
              setDragPosition(null);
              if (e.currentTarget.hasPointerCapture?.(e.pointerId))
                e.currentTarget.releasePointerCapture(e.pointerId);
            }}
            onPointerCancel={() => {
              drag.current = null;
              dragged.current = false;
              setDragPosition(null);
            }}
            onKeyDown={(e) => {
              const direction: Record<string, { x: number; y: number }> = {
                ArrowLeft: { x: -1, y: 0 },
                ArrowRight: { x: 1, y: 0 },
                ArrowUp: { x: 0, y: -1 },
                ArrowDown: { x: 0, y: 1 },
              };
              const d = direction[e.key];
              if (!d) return;
              e.preventDefault();
              const step = e.shiftKey ? 40 : 10;
              props.onPosition({
                x: travelX
                  ? clamp(preferences.position.x + (d.x * step) / travelX, 0, 1)
                  : 0,
                y: travelY
                  ? clamp(preferences.position.y + (d.y * step) / travelY, 0, 1)
                  : 0,
              });
            }}
          >
            <Icon name={(active?.kind ?? "overview") as IconName} size={21} />
          </button>
          {menu && (
            <div
              ref={popup}
              id="continuo-quick-navigation"
              role="dialog"
              aria-label="快捷导航"
              className="navigation-popup"
              style={{
                left: panelLeft,
                top: panelTop,
                width: panelWidth,
                maxHeight: panelHeight,
              }}
            >
              <header>
                <div>
                  <h2>快捷导航</h2>
                  <p>{active?.label ?? "Continuo"}</p>
                </div>
                <button
                  className="icon-button"
                  aria-label="关闭菜单"
                  onClick={() => {
                    setMenu(false);
                    ball.current?.focus();
                  }}
                >
                  <Icon name="close" size={18} />
                </button>
              </header>
              <div className="navigation-popup-body">{navigation}</div>
              <footer>
                <button className="primary" onClick={() => changeMode("full")}>
                  <Icon name="panel" size={16} />
                  展开完整侧栏
                </button>
                <button onClick={() => changeMode("icons")}>
                  <Icon name="panel" size={16} />
                  图标栏模式
                </button>
                <button className="text-button" onClick={configure}>
                  <Icon name="settings" size={16} />
                  导航设置
                </button>
              </footer>
            </div>
          )}
        </>
      )}
      {settings && (
        <dialog
          ref={dialog}
          className="navigation-settings"
          aria-label="导航设置"
          onCancel={(e) => {
            e.preventDefault();
            setSettings(false);
          }}
        >
          <header>
            <div>
              <h2>导航设置</h2>
              <p>按习惯选择显示方式和可选功能。</p>
            </div>
            <button
              className="icon-button"
              aria-label="关闭导航设置"
              onClick={() => setSettings(false)}
            >
              <Icon name="close" size={18} />
            </button>
          </header>
          <section>
            <h3>显示方式</h3>
            <div
              className="navigation-mode-options"
              role="group"
              aria-label="导航显示方式"
            >
              {(
                [
                  { mode: "full", label: "完整侧栏", icon: "panel" },
                  { mode: "icons", label: "图标侧栏", icon: "panel" },
                  { mode: "floating", label: "悬浮球", icon: "floating" },
                ] as const
              ).map((o) => (
                <button
                  key={o.mode}
                  aria-pressed={preferences.mode === o.mode}
                  onClick={() => changeMode(o.mode)}
                >
                  <Icon name={o.icon} size={19} />
                  {o.label}
                </button>
              ))}
            </div>
          </section>
          <section>
            <h3>可选功能</h3>
            <p>需要时开启任务记录或会话管理入口。</p>
            {(["task", "session"] as OptionalModule[]).map((kind) => (
              <label className="navigation-option" key={kind}>
                <span>
                  <strong>{kind === "task" ? "任务" : "会话"}</strong>
                  <small>
                    {kind === "task"
                      ? "记录目标、进展和下一步"
                      : "管理会话引用与接续材料"}
                  </small>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  aria-label={kind === "task" ? "显示任务模块" : "显示会话模块"}
                  checked={preferences.optional[kind]}
                  disabled={props.busy || optionalBusy}
                  onChange={(e) => void optionalChange(kind, e.target.checked)}
                />
              </label>
            ))}
            <p className="help">
              关闭入口保留已有记录。显示偏好保存在这台设备的当前客户端。
            </p>
          </section>
        </dialog>
      )}
    </>
  );
}
