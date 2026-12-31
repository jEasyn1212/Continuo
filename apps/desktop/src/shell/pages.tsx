import type { ReactNode } from "react";
import type { Part, PageId as OldPage } from "../common/shell";
import type { IconName } from "../design";
import * as agents from "../pages/agents";
import * as connections from "../pages/connections";
import * as prompts from "../pages/prompts";
import * as settings from "../pages/settings";
import * as skills from "../pages/skills";
import * as start from "../pages/start";
import * as sync from "../pages/sync";
import * as todo from "../pages/todo";
import { to, type PageId } from "./route";

export type MainPage = Exclude<PageId, "start" | "old">;
interface Entry {
  id: MainPage;
  title: string;
  icon: IconName;
  Page: () => ReactNode;
  ready: boolean;
}
/** 侧栏的 7 个入口，按这个顺序。⌘1 到 ⌘7 也按它。 */
export const MAIN: Entry[] = [
  { id: "todo", title: "待处理", icon: "todo", ...todo },
  { id: "prompts", title: "提示词", icon: "prompt", ...prompts },
  { id: "skills", title: "技能", icon: "skill", ...skills },
  { id: "connections", title: "MCP 连接", icon: "mcp", ...connections },
  { id: "agents", title: "Agent", icon: "agent", ...agents },
  { id: "sync", title: "同步", icon: "sync", ...sync },
  { id: "settings", title: "设置", icon: "settings", ...settings },
];
export const settingsParts = settings.PARTS;
export const Start = start.Page;
export const startReady = start.ready;
/** 还有页面没做完：侧栏里留着去旧界面的路。 */
export const unfinishedPages = !start.ready || MAIN.some((page) => !page.ready);

/** 旧页面的名字换成新地址。那一页还没做好就仍然去旧的，功能不断档。 */
export function addressOf(page: OldPage, part?: Part, item?: string): string {
  const rest = part ? [part, ...(item ? [item] : [])] : [];
  const old = to("old", page, ...rest);
  if (page === "library") return prompts.ready ? to("prompts") : old;
  if (page === "machine") return agents.ready ? to("agents") : old;
  if (part === "waiting")
    return todo.ready ? to("todo", ...(item ? [item] : [])) : old;
  // 「App 会自己同步」的说明在设置的「通用」里。
  if (part === "disclosure" && settings.ready) return to("settings", "general");
  if (part === "secrets" && settings.ready) return to("settings", "secrets");
  return sync.ready ? to("sync") : old;
}
