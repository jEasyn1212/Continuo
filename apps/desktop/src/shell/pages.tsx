import type { ReactNode } from "react";
import type { PageId } from "../common/shell";
import type { IconName } from "../design";
import * as agents from "../pages/agents";
import * as connections from "../pages/connections";
import * as prompts from "../pages/prompts";
import * as settings from "../pages/settings";
import * as skills from "../pages/skills";
import * as start from "../pages/start";
import * as sync from "../pages/sync";
import * as todo from "../pages/todo";

interface Entry {
  id: PageId;
  title: string;
  icon: IconName;
  Page: () => ReactNode;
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
