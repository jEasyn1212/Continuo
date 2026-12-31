import type { ReactNode } from "react";
import { useConnection } from "../common/connection";
import { useShell } from "../common/shell";
import { useConfigs, useLibrary, useTodos } from "../data";
import { agoText, Icon, Logo } from "../design";
import type { Status } from "../common/sync/model";
import { MAIN, unfinishedPages, type MainPage } from "./pages";
import { to } from "./route";

/** 「同步」右边那几个字。`due`：停着了，只有人能让它接着走。 */
export function syncWord(sync: Status | null): { text: string; due?: boolean } {
  if (!sync) return { text: "" };
  if (sync.conflicts.length) return { text: "等你选" };
  if (sync.failure || sync.paused || sync.repair || sync.publication?.stop)
    return { text: "没同步上", due: true };
  if (!sync.remote_configured) return { text: "没连仓库" };
  if (sync.unpushed) return { text: `${sync.unpushed} 次没推` };
  return { text: sync.fetched_at ? agoText(sync.fetched_at) : "" };
}

export function Side({
  at,
  onFind,
}: {
  /** `null`：在旧界面里。 */
  at: MainPage | null;
  onFind: () => void;
}) {
  const { sync } = useShell();
  const { connection } = useConnection();
  const { notes, skills, connections, ready } = useLibrary();
  const { configs } = useConfigs();
  const { count, unread } = useTodos();
  const { text, due } = syncWord(sync);
  // 没读到就不写数字，不写成 0。
  const n = (value: number, known = ready) =>
    known && <span className="n">{value}</span>;
  const end: Record<MainPage, ReactNode> = {
    todo:
      count === null ? null : count > 0 ? (
        <span className="n due" aria-label={`${count} 件`}>
          {count}
        </span>
      ) : (
        unread.length > 0 && <span className="n">没读全</span>
      ),
    prompts: n(notes.length),
    skills: n(skills.length),
    connections: n(connections.length),
    agents: n(configs.length, configs.length > 0),
    sync: text && <span className={due ? "n mark" : "n"}>{text}</span>,
    settings: null,
  };
  const link = (id: MainPage) => {
    const { title, icon } = MAIN.find((page) => page.id === id)!;
    return (
      <a
        key={id}
        href={to(id)}
        title={title}
        aria-current={at === id ? "page" : undefined}
      >
        <Icon name={icon} />
        <span className="word">{title}</span>
        {end[id]}
      </a>
    );
  };
  const { write, network, admin } = connection.permissions;
  const off = [
    !write && "保存",
    !network && "联网",
    !admin && "读这台电脑的配置",
  ].filter(Boolean);
  return (
    <div className="ui">
      <nav className="side" aria-label="主导航">
        <div className="brand">
          <Logo />
          <span className="word">Continuo</span>
        </div>
        <button
          type="button"
          className="find"
          onClick={onFind}
          title="找任何东西 ⌘K"
        >
          <Icon name="search" />
          <span className="word">找任何东西</span>
          <kbd>⌘K</kbd>
        </button>
        <div className="nav">{link("todo")}</div>
        <div className="nav">
          {(["prompts", "skills", "connections"] as const).map(link)}
        </div>
        <div className="nav">{(["agents", "sync"] as const).map(link)}</div>
        <div className="foot">
          {connection.mode === "web" && off.length > 0 && (
            <p className="word sub small web-note">
              网页，没开：{off.join("、")}
            </p>
          )}
          <div className="nav">
            {unfinishedPages && (
              <a href={to("old", "library")} title="旧界面">
                <Icon name="undo" />
                <span className="word">旧界面</span>
              </a>
            )}
            {link("settings")}
          </div>
        </div>
      </nav>
    </div>
  );
}
