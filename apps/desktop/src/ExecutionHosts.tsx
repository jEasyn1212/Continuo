import { useEffect, useState } from "react";
import { connectionControl, type ConnectionState, type Host } from "./api";
import { Icon, HelpTip } from "./ui";
import { useDiscardConfirmation } from "./useDiscardConfirmation";
type Props = {
  disabled: boolean;
  signal: unknown;
  beforeSwitch: () => Promise<boolean>;
  onChanged: () => Promise<void>;
  onBusy: (busy: boolean) => void;
};
const blank = (): Host => ({
  id: "",
  label: "",
  destination: "",
  binary: "",
  data_dir: "",
  revision: "",
  permissions: {
    writes: false,
    admin: false,
    sync: false,
    probes: false,
    processes: false,
  },
});
export function ExecutionHosts({
  disabled,
  signal,
  beforeSwitch,
  onChanged,
  onBusy,
}: Props) {
  const [state, setState] = useState<ConnectionState | null>(null),
    [open, setOpen] = useState(false),
    [draft, setDraft] = useState<Host | null>(null),
    [dirty, setDirty] = useState(false),
    [busy, setBusy] = useState(false),
    [error, setError] = useState(""),
    [diagnostic, setDiagnostic] = useState<{
      ready: boolean;
      binary?: string;
      data_dir?: string;
      version?: string;
      data_exists?: boolean;
      message?: string;
    } | null>(null);
  const { confirm, confirmation } = useDiscardConfirmation();
  async function load() {
    const s = await connectionControl<ConnectionState>("status");
    setState(s);
    return s;
  }
  useEffect(() => {
    let canceled = false;
    void connectionControl<ConnectionState>("status")
      .then((s) => {
        if (!canceled) setState(s);
      })
      .catch((e) => {
        if (!canceled) setError(String(e));
      });
    return () => {
      canceled = true;
    };
  }, [signal]);
  async function action(fn: () => Promise<void>) {
    setBusy(true);
    onBusy(true);
    setError("");
    try {
      await fn();
    } catch (e) {
      setError(String(e));
      try {
        await load();
      } catch {}
    } finally {
      setBusy(false);
      onBusy(false);
    }
  }
  async function select(id: string, reconnect = false) {
    if (!(await beforeSwitch())) return;
    await action(async () => {
      const s = await connectionControl<ConnectionState>(
        reconnect ? "reconnect" : "select",
        { id, expected_revision: state!.revision },
      );
      setState(s);
      setOpen(false);
      setDraft(null);
      setDirty(false);
      await onChanged();
    });
  }
  async function close() {
    if (dirty && !(await confirm("关闭将放弃尚未保存的 SSH 配置。"))) return;
    setDraft(null);
    setDiagnostic(null);
    setDirty(false);
    setOpen(false);
  }
  const remote = state?.execution.kind === "ssh";
  return (
    <>
      <button
        className={`execution-switch ${remote ? "remote" : ""}`}
        aria-label="选择执行主机"
        disabled={disabled || busy}
        onClick={() => {
          setOpen(true);
          setError("");
          void load().catch((e) => setError(String(e)));
        }}
      >
        <Icon name="device" size={14} />
        {state?.execution.label ?? "本机"}
        <small>{remote ? "SSH" : "本地"}</small>
        <Icon name="chevron" size={12} />
      </button>
      {open && (
        <div className="execution-dialog-backdrop">
          <section
            role="dialog"
            aria-modal="true"
            aria-label="执行主机"
            className="execution-dialog"
          >
            <header>
              <div>
                <h2>执行主机</h2>
                <p>界面在这里，数据和 agent 配置在所选主机。</p>
              </div>
              <button
                className="secondary"
                disabled={busy}
                onClick={() => void close()}
              >
                关闭
              </button>
            </header>
            {error && (
              <p className="error" role="alert">
                {error}
              </p>
            )}
            {state?.compatible === false && (
              <p className="notice" role="status">
                远端 CLI 需要升级，才能使用完整应用、自动更新和目录浏览。版本：
                {state.version?.version ?? "未知"}
              </p>
            )}
            {draft ? (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  void action(async () => {
                    const s = await connectionControl<ConnectionState>("save", {
                      host: draft,
                      expected_revision: state!.revision,
                    });
                    setState(s);
                    setDraft(null);
                    setDirty(false);
                  });
                }}
              >
                <fieldset disabled={busy} className="execution-form">
                  <label>
                    主机名称
                    <input
                      required
                      maxLength={80}
                      placeholder="例如 Mini"
                      value={draft.label}
                      onChange={(e) => {
                        setDraft({ ...draft, label: e.target.value });
                        setDirty(true);
                      }}
                    />
                  </label>
                  <label>
                    SSH 别名或 user@host
                    <input
                      required
                      placeholder="例如 mini（使用 ~/.ssh/config）"
                      value={draft.destination}
                      onChange={(e) => {
                        setDraft({ ...draft, destination: e.target.value });
                        setDirty(true);
                      }}
                    />
                  </label>
                  <div className="ssh-discovery">
                    <button
                      type="button"
                      disabled={busy || !draft.destination}
                      onClick={() =>
                        void action(async () => {
                          const d = await connectionControl<{
                            ready: boolean;
                            binary?: string;
                            data_dir?: string;
                            version?: string;
                            data_exists?: boolean;
                            message?: string;
                          }>("probe", {
                            destination: draft.destination,
                            binary: draft.binary,
                            data_dir: draft.data_dir,
                          });
                          setDiagnostic(d);
                          if (d.ready) {
                            setDraft({
                              ...draft,
                              binary: d.binary!,
                              data_dir: d.data_dir!,
                            });
                            setDirty(true);
                          }
                        })
                      }
                    >
                      <Icon name="refresh" />
                      检测连接与路径
                    </button>
                    <HelpTip label="SSH 检测">
                      使用系统 SSH，只检测 Continuo CLI
                      位置和版本，不修改远端数据。使用
                      ~/.ssh/config；首次连接需在终端核对主机指纹。
                    </HelpTip>
                  </div>
                  {diagnostic && (
                    <p
                      className={diagnostic.ready ? "notice" : "notice error"}
                      role="status"
                    >
                      {diagnostic.ready
                        ? `已找到 Continuo ${diagnostic.version} · ${diagnostic.data_exists ? "已有数据目录" : "连接后将创建数据目录"}`
                        : diagnostic.message}
                    </p>
                  )}
                  <label>
                    远程 Continuo CLI 路径
                    <input
                      required
                      placeholder="远程主机上 continuo 的绝对路径"
                      value={draft.binary}
                      onChange={(e) => {
                        setDraft({ ...draft, binary: e.target.value });
                        setDirty(true);
                      }}
                    />
                  </label>
                  <label>
                    远程数据目录
                    <input
                      required
                      placeholder="远程主机上 vault 的绝对路径"
                      value={draft.data_dir}
                      onChange={(e) => {
                        setDraft({ ...draft, data_dir: e.target.value });
                        setDirty(true);
                      }}
                    />
                  </label>
                  <div className="execution-permissions">
                    <h3>允许远程操作</h3>
                    {(
                      [
                        ["writes", "修改内容"],
                        ["admin", "配置 agent、Skill 与目录"],
                        ["sync", "访问 GitHub 与同步存储"],
                        ["probes", "执行明确确认的 MCP 检查"],
                        ["processes", "执行明确确认的受管进程操作"],
                      ] as const
                    ).map(([key, label]) => (
                      <label key={key}>
                        <input
                          type="checkbox"
                          checked={draft.permissions[key]}
                          onChange={(e) => {
                            const permissions = {
                              ...draft.permissions,
                              [key]: e.target.checked,
                            };
                            if (!permissions.writes) {
                              permissions.admin = false;
                              permissions.sync = false;
                              permissions.probes = false;
                              permissions.processes = false;
                            }
                            if (!permissions.admin) {
                              permissions.probes = false;
                              permissions.processes = false;
                            }
                            setDraft({ ...draft, permissions });
                            setDirty(true);
                          }}
                          disabled={
                            (key !== "writes" && !draft.permissions.writes) ||
                            (["probes", "processes"].includes(key) &&
                              !draft.permissions.admin)
                          }
                        />
                        {label}
                      </label>
                    ))}
                  </div>
                  <p className="help">
                    默认只读。SSH
                    使用系统配置、密钥和已验证的主机指纹；不保存密码。保存后选择连接，修改当前配置后需重新连接。
                  </p>
                  <div className="actions">
                    <button className="primary">保存 SSH 主机</button>
                    <button
                      className="secondary"
                      type="button"
                      onClick={() =>
                        void (async () => {
                          if (
                            dirty &&
                            !(await confirm("放弃尚未保存的 SSH 配置？"))
                          )
                            return;
                          setDraft(null);
                          setDirty(false);
                        })()
                      }
                    >
                      取消编辑
                    </button>
                  </div>
                </fieldset>
              </form>
            ) : (
              <>
                <div className="execution-host-row">
                  <div>
                    <strong>本机</strong>
                    <small>当前客户端设备的数据和配置</small>
                  </div>
                  {!remote ? (
                    <span className="scope-state is-on">当前主机</span>
                  ) : (
                    <button
                      disabled={busy || !state?.control_writable}
                      onClick={() => void select("local")}
                    >
                      切换本机
                    </button>
                  )}
                </div>
                {state?.hosts.map((host) => (
                  <div className="execution-host-row" key={host.id}>
                    <div>
                      <strong>{host.label}</strong>
                      <small>
                        {host.destination} ·{" "}
                        {host.permissions.writes ? "允许修改" : "只读"}
                      </small>
                      <code>{host.data_dir}</code>
                    </div>
                    <div className="execution-host-actions">
                      {state.selected === host.id ? (
                        <>
                          <span className="scope-state">
                            {state.execution.connected
                              ? "当前主机"
                              : "连接未建立 / 已断开"}
                          </span>
                          <button
                            disabled={busy || !state.control_writable}
                            onClick={() => void select(host.id, true)}
                          >
                            重新连接
                          </button>
                        </>
                      ) : (
                        <button
                          disabled={busy || !state.control_writable}
                          onClick={() => void select(host.id)}
                        >
                          连接
                        </button>
                      )}
                      <button
                        className="secondary"
                        disabled={busy || !state.control_writable}
                        onClick={() => {
                          setDraft(structuredClone(host));
                          setDirty(false);
                        }}
                      >
                        编辑
                      </button>
                      {state.selected !== host.id && (
                        <button
                          className="secondary"
                          disabled={busy || !state.control_writable}
                          onClick={() =>
                            void action(async () => {
                              if (
                                !(await confirm(
                                  `移除 ${host.label} 的连接配置？远程文件保留。`,
                                ))
                              )
                                return;
                              setState(
                                await connectionControl<ConnectionState>(
                                  "remove",
                                  {
                                    id: host.id,
                                    expected_revision: state.revision,
                                  },
                                ),
                              );
                            })
                          }
                        >
                          移除
                        </button>
                      )}
                    </div>
                  </div>
                ))}
                <div className="actions">
                  <button
                    className="primary"
                    disabled={busy || !state?.control_writable}
                    onClick={() => {
                      setDraft(blank());
                      setDiagnostic(null);
                      setDirty(false);
                    }}
                  >
                    ＋ 添加 SSH 主机
                  </button>
                </div>
                <p className="help">
                  SSH
                  连接只传输操作请求。选择远程主机后，路径与文件都属于远程主机；Git
                  跨设备同步仍是独立功能。
                </p>
              </>
            )}
          </section>
        </div>
      )}
      {confirmation}
    </>
  );
}
