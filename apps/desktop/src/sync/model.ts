import {
  type Beside,
  countsOf,
  call,
  patient,
  ServiceError,
  useNames,
  visible,
  type CodeChange,
  type ConfirmationRequest,
  type Declined,
  type HeldEntry,
  type Stopped,
  type SyncStatus,
  type Counts,
  type Waits,
  type Unreached,
  type Version,
} from "../common";

/*
 * What the service answers on this page. Fields marked `?` came later than the rest: without
 * them the page says 「这一版还看不到」 and never guesses.
 */

export type Slot = "always" | "on_demand" | "skill" | "mcp";
export interface FileChange {
  path: string;
  change: "create" | "modify" | "remove";
  diff?: string;
  unavailable?: Unavailable;
}
/** `defer`: it goes on waiting; `revoke`: this version is not wanted. */
export type Decision = "accept" | "defer" | "revoke";
export type Unavailable = "encrypted" | "binary" | "too_large";
export interface Held extends HeldEntry {
  key: { target: string; slot: Slot; id: string };
  class: "auto" | "confirm" | "ask" | "pause";
  commits: string[];
  since: number;
  effects: ConfirmationRequest["effects"];
  changes?: FileChange[] | null;
  /** Digest of exactly what is shown; the decision is refused when it moved. */
  version?: string;
  /** The other items that accepting this one accepts too: `target:slot:id`. */
  with?: string[];
  /** Only of one that cannot be read. */
  broken?: Version | null;
  kept?: Version | null;
}
export interface ApplyRecord {
  id: string;
  kind: "auto" | "confirmed" | "undo";
  at: number;
  commit: string | null;
  entries: string[];
  /** For an undo the record it undid, otherwise the undo that undid this one. */
  undo?: string | null;
  /** The takeover that wrote it: given back as a whole, never undone by itself. */
  batch?: string;
  changes?: FileChange[];
}
export interface Pin {
  item: string;
  /** Empty when it was left by 「不要这次改动」 instead of an undo. */
  record: string;
  at: number;
}
export interface Side {
  deleted: boolean;
  files: { path: string; text?: string; unavailable?: Unavailable }[];
  /** The sets that use it on this side. */
  sets?: SetName[];
}
export interface SetName {
  id: string;
  /** What people call it; the ID where it has no title. */
  title: string;
}
/** What keeping an entry does to the sets, when the other side deleted it. */
export interface Keep {
  back: SetName[];
  /** Deleted on the other side as well, so it cannot go back there. */
  gone: SetName[];
  /** It was renamed there: `by` is in its place. */
  replaced: (SetName & { by: string })[];
}
export interface Conflict {
  entry: string;
  /** The same for all conflicts of one sync: they are decided together. */
  version?: string;
  local: Side;
  remote: Side;
  /** `null` while both sides still have it. */
  keep?: Keep | null;
}
export interface HeldList {
  held: Held[];
  /** Why the entries of a landing wait for its agent, as it is now. */
  stopped?: (Stopped & { target: string })[];
  pins: Pin[];
  records: ApplyRecord[];
  conflicts?: Conflict[];
  /** What one change of library code stopped, to be decided at once. */
  code_changes?: CodeChange[];
  /** What was turned down or undone of that, until it changes again. */
  declined?: Declined[];
}
export type RepairAction =
  | "review_main"
  | "resume_import"
  | "abandon"
  | "normalize_paths"
  /** Old mistakes in the history of the private repository. */
  | "skip_history"
  /** The three for an operation whose push was interrupted, and for the record of it. */
  | "give_up"
  | "publish_again"
  | "rebuild_record";
/** An operation nobody knows yet whether it was pushed. */
export interface Unfinished {
  title: string;
  /** Why no sync settles it: only the person can decide. */
  stop: "built_on" | "taken_back" | "replaced" | null;
}
export type Status = SyncStatus & {
  path_backups?: { commit: string; name: string; remove: string }[];
  source?: { stamp?: unknown; drafts?: string[] } | null;
  repair?: { action: RepairAction } | null;
  publication?: Unfinished | null;
  external_paths?: string[];
  /** Landings that share a file and want different things in it, from an earlier version. */
  disagreeing?: Beside[];
};
/** What became of an operation whose push had been interrupted. */
export interface Settled {
  title: string;
  publication: "published" | "not_published";
  /** The person had given it up, and it had arrived nevertheless; `undo` says how to undo it. */
  given_up?: boolean;
  undo?: string;
  /** Published, but what goes with it could not be done here; or why it was not taken. */
  error?: { message: string };
  /** Of an encryption: files of agents only this account reads now, and those left as they were. */
  tightened?: string[];
  not_tightened?: { path: string }[];
}
export interface RunReport {
  /** `null`: no remote is configured. */
  remote: string | null;
  pushed: boolean;
  /** Commits this round pushed, and commits that are still only here. */
  sent?: number;
  unpushed?: number | null;
  /** `false`: pushed, but this machine could not write that down; the next round does. */
  recorded?: boolean;
  settled?: Settled;
  takeover?: { alerts?: unknown[]; error?: unknown };
  apply: {
    applied?: unknown[];
    held?: (Pick<Held, "unreachable"> & Waits)[];
    /** `null`: could not be worked out this time. */
    code_changes?: CodeChange[] | null;
    /** Agents that were not written although there is something new for them. */
    stopped?: (Stopped & { target: string })[];
    /** Landings left out because of one place; also `last_error.landings` of `sync.status`. */
    unreachable?: Unreached[];
    /** Folders a landing left with something still in them. */
    left?: { target: string; home: string; removable: boolean }[];
    disclosure?: string[] | null;
    error?: { code: string; message: string; details?: object };
  };
}
export interface Finding {
  path: string;
  rule: string;
  /** Already in history that was not pushed. */
  commit?: string;
}
export interface DeviceList {
  recipients: Recipients | null;
  /** The list that arrived and was not confirmed on this machine yet. */
  review: Recipients | null;
  paused: boolean;
  pending?: { device: string; pairing_code: string; fingerprint?: string }[];
  this_device?: {
    id: string;
    member: boolean;
    key: "file" | "keychain" | null;
    pairing_code?: string;
  };
}
export interface Recipients {
  generation: number;
  recovery: string | null;
  devices: {
    id: string;
    public_key: string;
    joined_at?: string | number;
    approved_by?: string;
  }[];
}
/** One connection where it is written: `target` and `entry` are what `secret.grant_again` takes. */
export interface LapsedRelease {
  target: string;
  /** Other landings that read the same place. */
  with: string[];
  entry: string;
  /** The secrets the connection uses. */
  ids: string[];
  /** Why it no longer holds, or has to be released by itself. */
  message: string;
}
export interface SecretList {
  published: string[];
  local_only: string[];
  drafts: string[];
  paused: boolean;
  /** Releases that no longer hold and can be renewed with one confirmation. `new_value`: `null`
   * where nobody compared the values yet; the confirmation does. */
  again?: (LapsedRelease & { new_value: boolean | null })[];
  /** Those that can only be renewed one by one. */
  alone?: LapsedRelease[];
  uses?: {
    id: string;
    target: string;
    entry?: string;
    /** `lapsed`: the release no longer holds, and the value still stands in the file.
     * `unknown`: cannot be told now, a change waits; an earlier value may still stand there.
     * `recorded`: nothing is written yet, the apply or takeover of the landing writes it. */
    status: "granted" | "recorded" | "pending" | "lapsed" | "unknown";
    /** Other landings that read the same file, also those without this connection. The ones with
     * it have their own row, and are released and taken back together with this one. */
    with?: string[];
    /** Where the value still stands and what to do; empty where a waiting change explains it. */
    manual_steps?: string[];
    /** Agents that read the file through a link of their own, in words. */
    beside?: string[];
    /** Those of them who came after the release, which does not count for them. */
    newcomers?: string[];
    /** What to do about the file before anything can be released into it. */
    why?: string;
  }[];
}

/** `secret.grant_again`: one row for each place, and only those that say so were written. */
export interface GrantedAgain {
  results: {
    target: string;
    entry: string;
    targets?: string[];
    status: "已放行" | "待配置";
    message?: string;
  }[];
}

const LAYERS: Record<string, string> = {
  notes: "文字",
  skills: "技能",
  "skills.d": "技能设置",
  mcp: "MCP",
  sets: "组合",
  layouts: "布局",
  secrets: "密钥",
  vendor: "第三方技能",
};
/** `notes/x` as people read it. */
export function useEntryName() {
  const nameOf = useNames();
  return (entry: string): { name: string; layer: string } => {
    const [layer, ...rest] = entry.split("/");
    return rest.length && LAYERS[layer]
      ? { name: nameOf(layer, rest.join("/")), layer: LAYERS[layer] }
      : { name: visible(entry), layer: "" };
  };
}

export const CHANGES = { create: "新增", modify: "修改", remove: "删除" };
export const UNAVAILABLE: Record<Unavailable, string> = {
  encrypted: "这个文件是加密的，这里不显示内容。",
  binary: "这不是文本文件，这里不显示内容。",
  too_large: "文件太大，没有显示全。请到知识库文件夹里看完整内容再决定。",
};

export const time = (seconds: number | null | undefined) =>
  seconds
    ? new Date(seconds * 1000).toLocaleString("zh-CN", {
        dateStyle: "medium",
        timeStyle: "short",
      })
    : "还没有过";
export function duration(seconds: number): string {
  const days = Math.floor(seconds / 86_400);
  if (days) return `${days} 天`;
  const hours = Math.floor(seconds / 3600);
  return hours
    ? `${hours} 小时`
    : `${Math.max(1, Math.floor(seconds / 60))} 分钟`;
}

/** Why an entry waits, in the words of the person who has to decide. */
export function reasonText({ reason, kind }: Held["reasons"][number]): string {
  if (reason === "effect")
    return (
      EFFECT_REASONS[kind ?? ""] ??
      "改动的影响判断不出来，所以先停在原来的版本。"
    );
  return REASONS[reason] ?? "这项改动需要你先看一遍。";
}
const EFFECT_REASONS: Record<string, string> = {
  dynamic_command: "改动里有 agent 读取时会自动运行的命令。",
  external_reference: "改动会引用库以外的文件。",
  tool_permission: "改动会影响 agent 能用哪些工具。",
  executable_bit: "有文件变成了可以直接运行的程序。",
  executable_content: "改动里有脚本或程序。",
  mcp_connection: "MCP 的连接方式变了，它会运行程序或连到别处。",
  secret_destination: "密钥会被交给新的去处。",
  deletion: "这一项会从本机删除。",
  layout_change: "布局变了。",
  takeover: "会替换 agent 自己的内容，原来的先备份。",
  visibility_expansion: "能看到这份内容的 agent 变多了。",
};
const REASONS: Record<string, string> = {
  off: "你设置了不自动应用这类改动。",
  pinned: "你在本机撤回过它，之后的改动都先问你。",
  own: "那个位置上已经有 agent 自己的内容。选「不要这次改动」，就一直留着它。",
  hand_edit: "本机的原生文件被手工改过，自动写入会盖掉那份改动。",
  double_edit: "两台电脑都改过这一项。",
  layout: "这个落点是新的、被去掉了，或者它的位置和设置变了。",
  not_granted: "它要用的密钥还没有在这台电脑上放行。",
  no_answer:
    "这次没有问到这个 agent 的版本，所以先不写它。再同步一次就会重新问版本。",
  version_unknown: "同步时认不出这个 agent 的版本，所以先不写它。",
  version_unsupported: "Continuo 不支持这个 agent 同步时的版本，所以先不写它。",
  unreadable: "它的开头写坏了，读不了，改好之前不会写进 agent。",
  unisolated: "有程序直接读着正在用的文件，现在换不到旧版本，所以先停下。",
  shared: "另一个落点也在用同一个文件，并且那边还在等确认。",
  order: "几篇文字换了先后，这样排会让其中某一行开始起作用。",
  summary: "它是离线期间积下的改动，要先看过汇总。",
};

const RULES: Record<string, [what: string, fix: string]> = {
  secret_value: [
    "里面像是有密钥或口令",
    "把它从文件里拿掉，改到「设备与密钥」里填写。已经泄露过的要去对方网站换一个。",
  ],
  absolute_path: [
    "写了这台电脑上的完整路径",
    "改成以 ~/ 开头的写法，换台电脑也能用。",
  ],
  symlink: ["是一个指向别处的链接", "换成真正的文件。"],
  submodule: ["是嵌套的 Git 仓库", "移走它，只留需要的文件。"],
  unreviewed_binary: [
    "是没有审过的程序或二进制文件",
    "移走它，或者重新导入并审一遍。",
  ],
  unexpected_executable: ["被标成了可以直接运行", "去掉可执行标记。"],
  unknown_path: ["不是知识库认识的位置", "移到正确的文件夹，或者移出知识库。"],
  git_metadata: ["是 Git 自己的文件", "移出知识库。"],
  gitattributes: ["会改变 Git 处理文件的方式", "移走这个文件。"],
  too_large: ["太大了", "拆小，或者移出知识库。"],
  invalid_ciphertext: [
    "应该是加密内容，但读出来不是",
    "到「设备与密钥」里重新填写。",
  ],
  invalid_format_v1: ["格式不对", "按格式改正后再检查。"],
  repo_mismatch: ["属于另一个知识库", "确认仓库没有被换掉。"],
};
export const ruleText = (rule: string) =>
  RULES[rule] ?? ["没有通过检查", "打开这个文件看一下，处理后再检查。"];

/** Findings of `scan_rejected`. */
export function findingsOf(error: unknown): Finding[] {
  const found = error instanceof ServiceError && error.details.findings;
  return Array.isArray(found) ? (found as Finding[]) : [];
}

/** Only the list says what each entry waits for, so nothing is known before it is read. */
export const waitingCounts = (
  status: Status,
  held: HeldList | undefined,
): Counts | undefined =>
  held || !status.held.length
    ? countsOf(held?.held ?? [], held?.code_changes)
    : undefined;

export const readHeld = () => patient(() => call<HeldList>("sync.held"));
