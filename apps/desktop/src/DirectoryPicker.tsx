import { useEffect, useRef, useState } from "react";
import { call, executionLabel, remoteExecution } from "./api";
import { Icon } from "./ui";
type Listing = {
  path: string;
  parent: string | null;
  home: string;
  entries: { name: string; path: string }[];
  truncated: boolean;
};
export function DirectoryPicker({
  value,
  onSelect,
  disabled,
  label,
}: {
  value: string;
  onSelect: (path: string) => void;
  disabled?: boolean;
  label?: string;
}) {
  const [open, setOpen] = useState(false),
    [listing, setListing] = useState<Listing | null>(null),
    [path, setPath] = useState(value),
    [hidden, setHidden] = useState(false),
    [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  const dialog = useRef<HTMLDialogElement>(null),
    request = useRef(0);
  useEffect(
    () => () => {
      request.current++;
    },
    [],
  );
  useEffect(() => {
    const node = dialog.current;
    if (open && node && !node.open) {
      if (typeof node.showModal === "function") node.showModal();
      else node.setAttribute("open", "");
    }
  }, [open]);
  async function load(path?: string, showHidden = hidden) {
    const serial = ++request.current;
    setBusy(true);
    setError("");
    try {
      const l = await call<Listing>("filesystem.browse", {
        ...(path ? { path } : {}),
        include_hidden: showHidden,
      });
      if (serial === request.current) {
        setListing(l);
        setPath(l.path);
      }
    } catch (e) {
      if (serial === request.current) setError(String(e));
    } finally {
      if (serial === request.current) setBusy(false);
    }
  }
  function close() {
    request.current++;
    setOpen(false);
    setBusy(false);
  }
  return (
    <>
      <button
        type="button"
        disabled={disabled}
        onClick={() => {
          setOpen(true);
          setListing(null);
          void load(value || undefined);
        }}
      >
        <Icon name="workspace" size={14} />
        {label ?? (remoteExecution() ? "浏览远程目录" : "浏览目录")}
      </button>
      {open && (
        <dialog
          ref={dialog}
          className="directory-picker"
          aria-label="选择执行主机目录"
          onCancel={(e) => {
            e.preventDefault();
            close();
          }}
        >
          <header>
            <h2>
              选择目录 <small>{executionLabel()}</small>
            </h2>
            <button type="button" onClick={close} aria-label="关闭目录选择">
              <Icon name="close" />
            </button>
          </header>
          <div className="directory-path">
            <input
              aria-label="目录路径"
              value={path}
              onChange={(e) => setPath(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  void load(path);
                }
              }}
            />
            <button
              type="button"
              disabled={busy}
              onClick={() => void load(path)}
            >
              前往
            </button>
          </div>
          <div className="directory-tools">
            <button
              type="button"
              disabled={busy || !listing?.parent}
              onClick={() => void load(listing?.parent ?? undefined)}
            >
              上一级
            </button>
            <button type="button" disabled={busy} onClick={() => void load()}>
              主目录
            </button>
            <label className="binding-choice">
              <input
                type="checkbox"
                checked={hidden}
                onChange={(e) => {
                  setHidden(e.target.checked);
                  void load(listing?.path, e.target.checked);
                }}
              />
              隐藏目录
            </label>
          </div>
          {error && (
            <p className="notice error" role="alert">
              {error}
            </p>
          )}
          <div className="directory-entries" aria-busy={busy}>
            {busy ? (
              <p role="status">正在读取目录…</p>
            ) : (
              listing?.entries.map((entry) => (
                <button
                  type="button"
                  key={entry.path}
                  onClick={() => void load(entry.path)}
                >
                  <Icon name="workspace" size={15} />
                  {entry.name}
                  <Icon name="chevron" size={13} />
                </button>
              ))
            )}
            {!busy && listing && !listing.entries.length && (
              <p className="help">没有子目录</p>
            )}
            {listing?.truncated && (
              <p className="notice">目录较多，请输入更具体的路径。</p>
            )}
          </div>
          <footer>
            <button type="button" onClick={close}>
              取消
            </button>
            <button
              type="button"
              className="primary"
              disabled={busy || !listing || !!error || path !== listing.path}
              onClick={() => {
                onSelect(listing!.path);
                close();
              }}
            >
              选择此目录
            </button>
          </footer>
        </dialog>
      )}
    </>
  );
}
