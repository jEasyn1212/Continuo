import { desktopAvailable, ServiceError } from "../api";
import { OPERATIONS } from "../operations";
import type { PageId } from "./shell";
import { useTitle } from "./agents";
import { plain, plainText } from "./plain";
import type { Unreached } from "./held";
import { waitsForAgent } from "./stopped";
import { oneLine, place } from "./visible";

export interface ErrorText {
  /** What happened, in one plain sentence. */
  title: string;
  /** What to do next. */
  next: string;
  /** The service's own words and code, folded away for troubleshooting. */
  detail?: string;
}

const RELOAD = "按 ⌘R 重新读一遍再试。";
/** Every code the service or a local entry point can answer (checked by `errors.test.tsx`). */
export const ERRORS: Record<string, [title: string, next: string]> = {
  not_connected: [
    "还没有连上本机服务",
    "在终端启动 Continuo Web，再打开它显示的一次性地址。用过的地址不能再用。",
  ],
  connection_lost: [
    "和本机服务的连接断了",
    "确认终端里的服务还在运行。刷新页面，先看改动有没有生效，再决定要不要重做。",
  ],
  service_unavailable: ["本机服务没有响应", "重新打开 Continuo 再试。"],
  web_unauthorized: [
    "这个网页会话已经失效",
    "回到终端重启 Continuo Web，打开新的一次性地址。",
  ],
  launch_refused: [
    "这个一次性地址不能再用",
    "回到终端重启 Continuo Web，打开新的地址。",
  ],
  web_unavailable: [
    "本机服务已经停止",
    "重启 Continuo Web，刷新后先看改动有没有生效。",
  ],
  origin_denied: ["这个地址不能使用", "请打开终端里显示的本机地址。"],
  client_required: ["这个地址不能使用", "请打开终端里显示的本机地址。"],
  invalid_request: ["请求没有被接受", RELOAD],
  not_supported: ["这台机器的系统还不支持这一步", "请在 Mac 上操作。"],
  usage: ["命令写法不对", "请对照命令说明检查。"],

  unknown_method: [
    "当前版本没有这个功能",
    "界面和本机服务的版本可能不一致，更新后再试。",
  ],
  not_implemented: ["这个功能尚未提供", "等后续版本，现在不用处理。"],
  invalid_params: ["填写的内容不符合要求", "检查后再试。"],
  input_too_large: ["内容太大了", "一次最多 1 MiB，请拆小后再试。"],
  permission_denied: ["这个入口没有开启需要的权限", ""],
  needs_local_confirmation: [
    "这一步要在本机确认",
    desktopAvailable
      ? "请到终端里做这一步。"
      : "请到 Continuo App 或终端里做这一步，浏览器不能代为确认。",
  ],
  confirmation_stale: [
    "内容在你确认之前又变了，没有做任何改动",
    "重新预览，核对后再确认。",
  ],
  confirmation_declined: ["没有确认，没有做任何改动", "需要时可以重新来一次。"],
  blocked: [
    "这一步现在不能做，没有做任何改动",
    "通常是有改动在等你决定，或者有内容还没整理好。先看下面的原因。",
  ],
  plan_changed: [
    "内容和刚才预览的不一样了，没有做任何改动",
    "重新预览，核对后再继续。",
  ],
  external_change: [
    "文件被其他程序改过，Continuo 没有覆盖它",
    "先看清楚那份改动要不要留，再重新预览。",
  ],
  journal_pending: [
    "上一次写入中断了，有文件要先处理",
    "到「待处理」：排在最前的那件写着写了哪些、哪些被别的程序改过。处理完再试。",
  ],
  probe_failed: [
    "有 agent 没有回答自己的版本，没有做任何改动",
    "电脑忙的时候会这样，重新预览一次就好。一直这样的话，在终端里运行它看看能不能打开。",
  ],
  busy: ["另一个 Continuo 操作正在进行", "等它结束后再试。"],
  syncing: ["正在同步", "这一轮取回或推送结束后再试。"],
  not_found: ["没有找到要看的内容", "它可能已被删除或改名，重新读一遍再看。"],
  already_exists: [
    "已经存在，没有重复创建",
    "换一个名字或位置，或者直接使用现有的。",
  ],
  invalid_format_v1: ["库里有文件的格式不对", "按下面提示的位置修正后再试。"],
  repo_mismatch: [
    "这不是原来那个库",
    "Continuo 已经停下。确认仓库没有被换掉或移动过。",
  ],
  out_of_scope: [
    "这个位置不在允许的范围内",
    "请选择主目录下的位置，不要经过指向别处的链接。",
  ],
  too_large: ["文件超过大小上限", "请拆小或排除这个文件。"],
  legacy_path_refused: [
    "这个位置放着旧版 Continuo 的数据，不能使用",
    "请换一个位置，旧数据不会被改动。",
  ],
  scan_rejected: [
    "检查发现不该进仓库的内容，已经拦下",
    "按下面列出的文件处理，常见的是密钥、本机路径或没审过的程序。",
  ],
  push_rejected: ["私有仓库没有接受这次推送", "先同步一次，取回对方的改动。"],
  git_failed: ["Git 操作没有成功", "检查网络和仓库的访问权限，再试一次。"],
  io_error: ["读写文件失败", "检查磁盘空间和文件权限，再试一次。"],
  internal_error: [
    "Continuo 内部出错了",
    "没有把握时先不要重试，留下排查信息。",
  ],
  cancelled: ["已取消，没有提交改动", "需要时可以重新来一次。"],
};

/** Why macOS did not verify the device owner; nothing was changed. */
const OWNER: Record<string, [title: string, next: string]> = {
  failed: [
    "macOS 没有验证通过，没有做任何改动",
    "用 Touch ID 或这台 Mac 的登录密码再试一次。",
  ],
  cancelled: [
    "macOS 验证被取消或超时，没有做任何改动",
    "需要时可以重新来一次。",
  ],
  unavailable: [
    "这台机器现在不能做系统验证，没有做任何改动",
    "需要 macOS，设置了登录密码，并且在本机登录了桌面。",
  ],
};

const minutes = (seconds: number) =>
  seconds < 60 ? `${seconds} 秒` : `${Math.ceil(seconds / 60)} 分钟`;

/** Why nothing was released; what to do about it is in the service's own words. */
const RELEASES: Record<string, string> = {
  none_together: "没有能一起允许的",
  not_lapsed: "有一条现在不能和别的一起允许，请重新读一遍再看",
  program_invalid: "要交给的程序或它带的参数不能用",
  secret_too_common: "这个密钥和文件里别的文字分不清，不能允许用它",
};
/** Nobody can tell which of the two it is. */
export const AWAY =
  "移走了的，放回来就行；还没装过的，先装好这个 agent 并运行一次。";
/** Why a round stopped before anything was sent: the private repository was not reached or not
 * trusted, or this computer's own copy cannot be read. */
const REMOTE: Record<string, [title: string, next: string]> = {
  remote_unreachable: [
    "连不上 GitHub，或者 GitHub 暂时不受理请求",
    "检查网络，过几分钟再试一次。",
  ],
  remote_unverified: [
    "没能核实私有仓库：看不懂 GitHub 的回答",
    "过一会儿再试。一直这样的话，更新 GitHub 命令行工具 gh 后再试。",
  ],
  github_cli_missing: [
    "这台电脑上没有找到能用的 gh，没法核实私有仓库",
    "gh 是 GitHub 的命令行工具。在终端运行 brew install gh 安装，再运行 gh auth login 登录。装过还是这样，就看看它所在的文件夹是不是别人也能改。",
  ],
  github_login: [
    "没有登录 GitHub，或者登录已经失效",
    "在终端运行 gh auth login 登录后再试。",
  ],
  repository_not_visible: [
    "私有仓库不存在，或者现在登录的 GitHub 账号看不到它",
    "确认仓库没有被删除或改名，再确认 gh 登录的账号有权限。",
  ],
  remote_empty: [
    "私有仓库里什么都没有，不能往里推",
    "这台电脑记着以前那个仓库里哪些电脑能打开密钥，要对得上才能推。到「设置」的「私有仓库」里点「换地址…」，换回原来那个，或者换成它的一份完整副本，再同步一次；再填一次这个空的没有用。原来那个没了、也没有副本的话，这一版还不能在空仓库里重新开始，本机的内容都还在。",
  ],
  local_git: [
    "这台电脑上保存的库历史读不出来，可能少了文件或文件坏了",
    "再同步一次。还是这样就先别删任何东西，留下排查信息。",
  ],
  git_settings: [
    "这台机器的 Git 设置会把内容送到别的地址，已经停下",
    "按排查信息里的设置名找到那一条，删掉后再试。",
  ],
};

/** What another landing keeps at a place a decision needs (`details.others`). */
interface Other {
  target: string;
  state: "waiting" | "kept" | "unchanged";
  wants: {
    removed?: boolean;
    install?: "symlink" | "copy";
    same_content?: boolean;
  } | null;
}
const STATE = {
  waiting: "，它自己也在等你决定",
  kept: "，因为你在这台电脑上选过不要这次改动",
  unchanged: "",
};
function otherText({ target, state, wants }: Other, title: Title) {
  const what = !wants
    ? "要什么现在还判断不了"
    : wants.removed
      ? state === "kept"
        ? "没有这一项"
        : "要移除这一项"
      : [
          wants.install && (wants.install === "copy" ? "要副本" : "要软链"),
          !wants.same_content && "要的内容是另一个版本",
        ]
          .filter(Boolean)
          .join("，");
  return `${title(target)} ${what || "要的和这次不同"}${STATE[state] ?? ""}`;
}

/** A file an unfinished write cannot go on over, and what it was before (`details.before`).
 * `backup` points to the original file bytes or a link descriptor. */
interface Before {
  path: string;
  was: "nothing" | "file" | "link" | "directory";
  backup?: string;
  mode?: string;
}
function backText({ path, was, backup, mode }: Before): string {
  if (was === "nothing") return `${path} 那时还没有，把现在的移走`;
  if (was === "directory") return `${path} 那时是一个文件夹，把它放回去`;
  if (!backup) return `${path} 的备份无法核对，请保留现场`;
  return was === "file"
    ? `${path} 的原文在 ${backup}，复制回去后将权限恢复为 ${mode}`
    : `${path} 那时是一个链接，指向哪里写在 ${backup} 的 data.target`;
}

/** What keeps the library folder at the code it has (`details.holding`): an entry, as
 * `target:slot:id`, or a file; `reason` is said by core. */
interface Holding {
  item?: string;
  path?: string;
  reason: string;
}
function entryText(item: string, title: Title): string {
  const [target, , id] = item.split(":");
  return id ? `${title(target)} 的 ${id}` : item;
}

/**
 * An open landing that has something else approved at a place it shares: `details.beside` of a
 * refused write, `sync.status`.`disagreeing` for what an earlier version left so.
 */
export interface Beside {
  target: string;
  path: string;
  /** `target:slot:id` of what differs. */
  items: string[];
  why: "waiting" | "kept" | "behind" | "layout";
}
/** What leads out of it, each a thing the person can do. */
export function besideText({ target, items, why }: Beside): string {
  const ids = [...new Set(items.map((item) => item.split(":")[2] ?? item))];
  const names = ids.length ? `的${ids.map((id) => `「${id}」`).join("")}` : "";
  switch (why) {
    case "waiting":
      return `${target} ${names}有改动在等你决定。先到「待处理」决定它，再来一次`;
    case "kept":
      return `${target} ${names}你选过保持不变。先到「同步」的记录里点「重新跟着更新」，同步一次，它又列在「待处理」里就同意，再来一次`;
    case "layout":
      return `这套配置给 ${target} 的内容和这里不一样。先在「提示词」「技能」「MCP 连接」里把两边改成一样，或者停用其中一份，再同步一次`;
    default:
      return `${target} ${names}还没跟上库里的。先同步一次，它列在「待处理」里就同意，再来一次`;
  }
}
/** The page of the first step, with what its button says: what the two have different first. */
export function besideStep(beside: Beside[]): {
  page: PageId;
  path: string[];
  text: string;
} {
  const apart = beside.find((b) => b.why === "layout");
  if (apart) {
    const [, slot, id] = apart.items[0]?.split(":") ?? [];
    const page =
      slot === "skill" ? "skills" : slot === "mcp" ? "connections" : "prompts";
    return { page, path: id ? [id] : [], text: "去看库里的内容" };
  }
  return beside.some((b) => b.why === "waiting")
    ? { page: "todo", path: [], text: "去决定" }
    : { page: "sync", path: [], text: "去同步" };
}

/** Why nothing is written into a landing, or released for it (`details.reason`). */
const CLOSED: Record<string, [title: string, next: string]> = {
  takeover_record: [
    "这是交接时写进去的，没有撤回",
    "交接动过的文件只能一起还原：到「设置」的「交接和还原」里点「全部还原到交接之前」。",
  ],
  given_back: [
    "这份配置已经还原到交接之前，没有写任何文件",
    "要继续写，到「Agent」里打开它点「重新写入」，或者到「设置」里再交接一次。",
  ],
  abandoned: [
    "这份配置的记录放弃过，没有写任何文件",
    "到「设置」里再交接一次，以后才会继续写。",
  ],
  not_started: [
    "还没有写进这个 agent，没有写任何文件",
    "先到「Agent」里打开它点「写进去」，或者到「设置」里交接，以后才会自动更新。",
  ],
  written_back: [
    "旧工具又写了这份配置的文件，免得来回覆盖，没有写任何文件",
    "停掉旧工具，删掉它写的内容，再同步一次就继续。是哪个工具、怎么停，写在「待处理」里；也可以到「Agent」里打开它自己写一次。",
  ],
  takeover_lost: [
    "这台电脑的交接记录不见了，先不写任何配置",
    "分不清哪些配置你已经还原。从备份放回状态目录里的 takeover/state.json，或者到「设置」里再交接一次。",
  ],
  backup_lost: [
    "撤回要用的备份丢了或者不完整，没有做任何改动",
    "别的写入照常能退。要让文件回到库里的内容，到「Agent」里打开这份配置重新写入。",
  ],
  source_changed: [
    "库里的内容和那次写入以前不一样了，没有撤回",
    "那次写入动过允许用的密钥，撤回要照库里现在的内容核对。先把这条连接改回当时的内容再撤回；只想用现在的内容，到「Agent」里打开这份配置重新写入。",
  ],
};

/** A later write that has to be taken back before the one asked for (`details.first`, the
 * newest first), and which entries of it are in the way. */
interface Later {
  kind: "apply" | "round" | "takeover";
  /** Seconds since 1970. */
  at?: number;
  items: string[];
}
const LATER: Record<Later["kind"], [string, string]> = {
  apply: ["写入", "到「Agent」打开这份配置，在「写入历史」里退回"],
  round: ["同步后写入", "到「同步」的记录里撤回"],
  takeover: ["交接", "到「设置」的「交接和还原」里全部还原"],
};
function laterText({ kind, at, items }: Later, title: Title): string {
  const [what, where] = LATER[kind];
  const when =
    at !== undefined &&
    new Date(at * 1000).toLocaleString("zh-CN", {
      dateStyle: "medium",
      timeStyle: "short",
    });
  return `${when ? `${when} 的` : ""}${what}（${some(items.map((item) => entryText(item, title)))}），${where}`;
}

interface Version {
  agent: string;
  before: string;
  now: string | null;
}
const versionText = ({ agent, before, now }: Version) =>
  now
    ? `${agent} 的版本从 ${before} 变成了 ${now}`
    : `${agent} 的版本原来是 ${before}，现在认不出了`;

/** The part of a round that did happen here, whatever became of its push. */
export const mergedText = ({
  received,
  applied,
}: ServiceError["details"]): string =>
  received === true
    ? `取回的改动已经合进这台电脑${applied ? `，写进 agent 的有 ${applied} 项` : ""}。`
    : "";

const NO_ANSWER = ["connection_lost", "service_unavailable", "web_unavailable"];
/** Nobody can tell whether the change happened: say so, read again, never repeat it. */
export function outcomeUnknown(error: unknown): boolean {
  return (
    error instanceof ServiceError &&
    (NO_ANSWER.includes(error.code) ||
      error.details.publication === "unknown" ||
      error.details.published === true)
  );
}

/** Why an interrupted operation waits for the person. */
const STOPS: Record<string, string> = {
  built_on: "没有推上去，本机后来又在它上面保存过",
  taken_back: "推上去过，后来私有仓库被退回去了",
  replaced: "推上去过，后来私有仓库变了，现在里面没有它",
};

/** One place in a file only a person can put right; core's message says which and how. */
const IN_FILE = [
  "duplicate_key",
  "unusual_format",
  "value_remains",
  "shared_record_missing",
];

type Title = (landing: string) => string;

/** Why a secret is not released for one landing (`details.for`), and what comes first. */
function notReleased(
  { reason, why, entry, path, says }: ServiceError["details"],
  landing: string,
): [title: string, next: string] {
  const connection = entry ? `连接「${String(entry)}」` : "连接";
  const file = path ? ` ${place(String(path))} 里` : "";
  if (reason === "no_route")
    return why === "not_here"
      ? [
          `${landing} 不在这台电脑现在用的这一套里，或者在这里停用了，没有允许`,
          "它现在没有要允许的连接。要用它，先把它放回这一套，或者重新启用。",
        ]
      : [
          `${landing} 没有用到这个密钥的${connection}，不用允许`,
          "重新读一遍，看列出来的是哪些连接。",
        ];
  if (reason === "native_mode")
    return [
      `没有允许 ${landing} 的${connection}用密钥：它的配置文件现在不能写`,
      says
        ? `${plainText(String(says))}。`
        : "先看看这个文件在不在、是不是你自己的，再允许。",
    ];
  if (why === "own")
    return [
      `没有允许 ${landing} 的${connection}用密钥：已经有一条同名的，不是 Continuo 写的`,
      `它在${file || "它自己的配置里"}。先到「设置」的「交接和还原」里把这个 agent 交给 Continuo，再回来允许。`,
    ];
  if (why === "not_applied")
    return [
      `没有允许 ${landing} 的${connection}用密钥：这条连接还没有写进去过`,
      "先到「Agent」里打开这份配置写一次，再回来允许。",
    ];
  return [
    `没有允许 ${landing} 的${connection}用密钥：文件里这一条被手改过`,
    `先到「待处理」看清${file}改了什么，选好留哪一份，再回来允许。`,
  ];
}

/** Why a target could not be composed or rendered after an edit (`details.targets[].message`). */
interface TargetProblem {
  target: string;
  code?: string;
  message: string;
  skill?: string;
  note?: string;
  line?: number;
}
const TARGET_REASONS: Record<string, [what: string, fix: string]> = {
  "same skill name has different content": [
    "有两个同名、但内容不一样的技能，不能同时给同一份配置",
    "先改「给谁用」（比如选「都不给」，先只存进库里），或者先不再给这些配置用原来那个同名的技能，再试一次",
  ],
  "conflicting note mode or trigger": [
    "同一条提示词在两处设了不一样的读法或触发条件",
    "检查「给谁用」，把读法改成一致再试",
  ],
  "required skill excluded for target": [
    "有技能依赖另一个技能，但那个技能没有给这份配置",
    "把被依赖的技能也给这份配置，或者先把需要它的技能从这份配置里拿掉",
  ],
  "cyclic skill dependency": [
    "有几个技能互相依赖，绕成了一圈",
    "打开相关技能的设置，解开循环依赖再试",
  ],
  "different credentials for the same service": [
    "同一个连接地址配了不同的密钥",
    "核对连接的密钥设置，改成一致或者分开给不同配置",
  ],
  "conflicting connection settings": [
    "同一条连接在不同地方的设置冲突",
    "核对连接和「给谁用」的设置，改成一致再试",
  ],
  "missing or unresolved variable": [
    "还有这台电脑的文件夹变量没有填",
    "到「设置」的「这台电脑用什么」里把缺少的文件夹填好，再试一次",
  ],
  "credential-like variable": [
    "文件夹变量里像是有密钥，不能直接放这里",
    "把密钥改填到「设置」的「密钥」里，再试一次",
  ],
  "invalid service address": [
    "连接的地址格式不对",
    "检查连接的网址写法，改对后再试",
  ],
};
function targetReason(msg: string): [what: string, fix: string] {
  const known = TARGET_REASONS[msg];
  if (known) return known;
  if (/[\u4e00-\u9fff]/.test(msg))
    return [plainText(msg).replace(/。$/, ""), "改好后再试一次"];
  const translated = plain(msg);
  if (!translated.raw)
    return [translated.text.replace(/。$/, ""), "调整设置或「给谁用」后再试"];
  return [
    "这一步和这份配置现在的设置冲突",
    "先调整改动内容或「给谁用」（比如先选「都不给」），详情见下面的排查信息",
  ];
}
function targetProblems(
  rows: TargetProblem[],
  reason: unknown,
  title: Title,
): [title: string, next: string] {
  if (typeof reason === "string" && /[\u4e00-\u9fff]/.test(reason)) {
    const clean = plainText(reason).replace(/。$/, "");
    const parts = clean.split("。");
    return [parts[0], `${parts.slice(1).join("。") || "处理好以后再试一次"}。`];
  }
  const byReason = new Map<string, { targets: string[]; fix: string }>();
  for (const row of rows) {
    const [what, fix] = targetReason(row.message);
    const group = byReason.get(what) ?? { targets: [], fix };
    const who = title(row.target);
    if (!group.targets.includes(who)) group.targets.push(who);
    byReason.set(what, group);
  }
  const someTargets = (list: string[]) =>
    list.length > 3
      ? `${list.slice(0, 3).join("、")} 等 ${list.length} 份配置`
      : list.join("、");
  const groups = [...byReason];
  if (groups.length === 1) {
    const [[what, { targets, fix }]] = groups;
    return [what, `涉及 ${someTargets(targets)}。${fix}。`];
  }
  const lines = groups.map(
    ([what, { targets }]) => `${someTargets(targets)}：${what}`,
  );
  return [
    "有几份配置现在算不出来，没有做任何改动",
    `${lines.join("；")}。${groups[0][1].fix}。`,
  ];
}

export function describeError(
  error: unknown,
  title: Title = (landing) => landing,
): ErrorText {
  if (!(error instanceof ServiceError))
    return {
      title: "界面出错了",
      next: "按 ⌘R 重新读一遍再试。",
      detail: error instanceof Error ? error.message : String(error),
    };
  const { code, message, details, method } = error;
  // The push began; only the private repository knows how it ended.
  if (details.publication === "unknown" && details.reason === "push_permission")
    return {
      title: "能从私有仓库取回，但推不上去",
      next: `${mergedText(details)}本机的改动都还在。检查这台电脑用的账号有没有这个仓库的推送权限，有了权限再同步一次；不想等，可以到「同步」里放弃这次操作。`,
      detail: detailOf(code, message, details),
    };
  if (details.reason === "publication_unfinished")
    return {
      title: "已经推上去了，但收尾前没能再问一次私有仓库",
      next: "本机还没有收尾，原来的内容都还在。联网后再同步一次，会接着收尾，不会再推一遍。",
      detail: detailOf(code, message, details),
    };
  if (details.publication === "unknown")
    return {
      title: `${code === "cancelled" ? "已取消；" : ""}还不能确定有没有推上去，下次同步会核对`,
      next: `${mergedText(details)}本机的改动都还在。下次同步会先查私有仓库，已经推上去的不会再推一遍。`,
      detail: detailOf(code, message, details),
    };
  if (details.reason === "publication_unsettled") {
    const operation = `上次的「${OPERATIONS[details.operation as keyof typeof OPERATIONS] ?? "敏感操作"}」`;
    if (details.stop)
      return {
        title: `${operation}${STOPS[String(details.stop)] ?? "停下了，要你决定"}`,
        next: "没有做任何改动。到「同步」里选怎么处理，处理完再来。",
      };
    return {
      title: `${operation}推送时断了，还不知道有没有推上去`,
      next: "没有做任何改动。联网后到「同步」点「立即同步」，核对完再来；不想做了，也可以在那里放弃这次操作。",
    };
  }
  if (details.reason === "publication_unasked")
    return {
      title: "现在连不上私有仓库，还不能决定",
      next: "这次操作推上去过，看不出它还在不在，所以没有做任何改动。联网后到「同步」点「立即同步」：还在就会收尾，不在了再来决定。",
    };
  // Core says in the person's words what is wrong with an address or a skill behind it.
  if (details.reason === "link")
    return {
      title: plainText(message),
      next: `${String(details.next)}。`,
      detail: details.stderr ? detailOf(code, message, details) : undefined,
    };
  if (details.reason === "publication_arrived")
    return {
      title: "这次操作已经推上去了，放弃不了",
      next: `先到「同步」点「立即同步」把它收尾。${String(details.undo ?? "要撤销，另外做一次相反的操作")}。`,
    };
  if (details.reason === "record_damaged")
    return {
      title: `本机的加密和设备记录坏了，读不出来：${String(details.file)}`,
      next: "没有做任何改动。到「同步」点「重建这份记录」，坏的那份会另存；有好的备份，也可以自己放回去。",
    };
  // The same write failed twice; only the person has it tried again.
  if (details.reason === "failed_before") {
    const { cause, path } = details as {
      cause?: { code: string; message: string };
      path?: string;
    };
    const why = cause
      ? describeError(new ServiceError(cause.code, cause.message))
      : { title: "写到一半程序被关掉了", next: "" };
    return {
      title: `同一处改动连续 ${String(details.count)} 次没有写成，已经退回原样${path ? `；停在 ${path}` : ""}`,
      next: `${why.title}。${why.next}${cause ? "处理好以后，" : ""}${String(details.next)}。`,
      detail: detailOf(code, message, details),
    };
  }
  if (code === "confirmation_declined" && details.assurance === "owner") {
    const [title, next] = OWNER[String(details.reason)] ?? OWNER.failed;
    return { title, next };
  }
  if (code === "out_of_scope" && details.path && details.reason) {
    const [what, ...then] = String(details.reason).split("；");
    return {
      title: `${details.path}：${what}`,
      next: then.length
        ? `${then.join("；")}。`
        : "把它换成普通目录，里面放链接指向的内容，再试一次。",
      detail: detailOf(code, message, details),
    };
  }
  // Which agent, where it was looked for and what to do: core knows, and says it.
  const said = typeof details.next === "string" ? details.next : "";
  if (said && waitsForAgent({ reasons: [{ reason: String(details.reason) }] }))
    return {
      title: plainText(message),
      next: said,
      detail: detailOf(code, message, details),
    };
  // One of Continuo's own records, not a file the person could split.
  if (code === "too_large" && typeof details.most === "number")
    return {
      title: plainText(message),
      next: `${said}。`,
      detail: detailOf(code, message, details),
    };
  if (details.reason === "owner_paused")
    return {
      title: details.damaged
        ? "系统验证的次数记录坏过，先按失败太多次处理，暂时不再弹出，没有做任何改动"
        : "系统验证连续几次没有通过，暂时不再弹出，没有做任何改动",
      next: `再等 ${minutes(Number(details.wait_seconds) || 300)}后重试。${said}`,
    };
  if (details.reason === "owner_count_busy")
    return {
      title: "有别的程序正占着系统验证的次数记录，没有做任何改动",
      next: said,
    };
  if (details.reason === "owner_count_unreadable")
    return {
      title: "读写不了系统验证的次数记录，没有做任何改动",
      next: `检查 ${String(details.file)} 和它所在文件夹的权限，或者把这个文件移走，再试一次。`,
    };
  if (code === "confirmation_declined" && details.reason === "input_cancelled")
    return {
      title: "没有输入完，没有做任何改动",
      next: "准备好密钥或口令后，再来一次。",
    };
  if (details.typed === "discarded")
    return {
      title:
        code === "probe_failed"
          ? ERRORS.probe_failed[0]
          : "输入的时候内容变了，没有做任何改动",
      next: "刚才输入的没有保存；如果那时显示过新的恢复口令，它也作废了。请重新来一次。",
    };
  if (
    code === "journal_pending" &&
    Array.isArray(details.moved) &&
    details.moved.length
  )
    return {
      title: "上一次写入中断了，写到一半的目录已经不在原处",
      next: `把原来的目录放回 ${details.moved.join("、")}，然后同步一次；放不回去，就到「待处理」里处理。在这之前不会改动别的文件。`,
      detail: detailOf(code, message, details),
    };
  const paths = names(details.paths);
  // A lock of Git in the library, and the programs that may hold it.
  if (Array.isArray(details.git)) {
    const programs = (details.git as { pid: number; name: string }[]).map(
      ({ pid, name }) => `${name}（进程 ${pid}）`,
    );
    return {
      title:
        code === "journal_pending"
          ? "库文件夹被别的程序占着，写到一半的内容还没退完"
          : "库文件夹被别的程序占着，没有做任何改动",
      next: `${programs.length ? `等它们结束，或者关掉：${some(programs)}` : "先关掉正在用这个文件夹的 Git 程序"}。然后同步一次，会先把没做完的做完，留下的锁也会清掉。要手工删 ${some(paths)}，先确认没有程序在用这个文件夹。`,
      detail: detailOf(code, message, details),
    };
  }
  if (code === "journal_pending" && Array.isArray(details.stuck))
    return {
      title: "写到一半没有成功，有文件退不回去，别的都已退回",
      next: `先让这些文件能写回去（没有写权限的改回来，锁定的解锁，写好后又被改过的决定留哪份）：${some(paths)}。然后同步一次，会先把它们退完。`,
      detail: detailOf(code, message, details),
    };
  const before = details.before as Before[] | undefined;
  if (code === "journal_pending" && Array.isArray(before) && before.length)
    return {
      title: "上一次写入停在一半，有文件后来又被改过，不敢替你决定",
      next: `到「待处理」里处理：改过的留着，其余的退回。要连改过的也退回，先把现在的内容另存一份，再改回那次写入之前的样子，别的内容都不行：${before.slice(0, 3).map(backText).join("；")}${before.length > 3 ? `；一共 ${before.length} 个，都在排查信息里` : ""}。然后同步一次。`,
      detail: detailOf(code, message, details),
    };
  // What `local.status` answers while a write is still open.
  if (method === "local.status" && code === "journal_pending")
    return {
      title: "上一次写入停在一半，这台电脑上的状态现在说不准",
      next: `同步一次，会先把它做完或者退回去。${paths.length ? `还没退回的文件：${some(paths)}。` : ""}`,
      detail: detailOf(code, message, details),
    };
  const kept = names(details.kept);
  if (details.rolled_back === true && kept.length)
    return {
      title: "写到一半有文件被其他程序改了，写过的已经退回，那份改动留着没动",
      next: `先看看 ${some(kept)} 里的改动要不要留，再重新预览。`,
      detail: detailOf(code, message, details),
    };
  const readers = Array.isArray(details.targets)
    ? details.targets
        .filter((t): t is string => typeof t === "string")
        .map(title)
        .join("、")
    : undefined;
  if (details.reason === "readers_differ")
    return {
      title: "几份配置共用这条连接，要的内容不一样，没有允许它用密钥",
      next: `${((details.differs as string[] | undefined) ?? []).join("；") || (readers ?? "")}。把它们改成一样的，再允许一次。`,
      detail: detailOf(code, message, details),
    };
  if (details.reason === "program_not_mapped")
    return {
      title: `还不知道命令「${String(details.command)}」是这台电脑上的哪个程序，没有允许它用密钥`,
      next: `到「MCP 连接」里打开这条连接，给 ${title(String(details.target))} 定好交给哪个程序，再允许一次。`,
      detail: detailOf(code, message, details),
    };
  if (IN_FILE.includes(String(details.reason)))
    return {
      title: "这个文件要先手工改一处，没有写入",
      next: `${plainText(message)}。`,
      detail: detailOf(code, message, details),
    };
  // One file of a skill: core says what is wrong with it and what helps.
  if (details.reason === "skill_file")
    return {
      title: plainText(message),
      next: said && `${said}。`,
      detail: detailOf(code, message, details),
    };
  if (Array.isArray(details.lines))
    return {
      title: `连接「${String(details.entry)}」在文件里可能还有允许过的密钥，没有写入`,
      next: `${plainText(message)}。`,
      detail: detailOf(code, message, details),
    };
  const refused = RELEASES[String(details.reason)];
  if (refused && code === "blocked")
    return {
      title: `${refused}，没有做任何改动`,
      next: `${plainText(message).replace(/。$/, "")}。`,
      detail: detailOf(code, message, details),
    };
  if (details.reason === "special_permissions")
    return {
      title:
        "这个文件的权限带特殊位，改了就没法原样还原，所以没有动它，没有做任何改动",
      next: `先去掉 ${String(details.path)} 的特殊权限位，或者允许自己写入它（例如在终端运行 chmod u-s,g-s,-t,u+rwX），再试一次。`,
      detail: detailOf(code, message, details),
    };
  if (details.reason === "note_head")
    return {
      title: "有一篇笔记的开头读不了，没有做任何改动",
      next: `${plainText(message)}。改好以后再试一次。`,
      detail: detailOf(code, message, details),
    };
  if (typeof details.for === "string") {
    const [why, next] = notReleased(details, title(details.for));
    return {
      title: why,
      next,
      detail: detailOf(code, message, details),
    };
  }
  if (["link", "hard_link"].includes(String(details.why)))
    return {
      title: "要读写的地方有一个链接，没有做任何改动",
      next: `${plainText(message)}。`,
      detail: detailOf(code, message, details),
    };
  if (details.reason === "native_changed")
    return {
      title: "这条连接在文件里被手改过，没有动它",
      next: `先到「待处理」看清${details.path ? ` ${String(details.path)} 里` : ""}改了什么，选好留哪一份，再试一次。`,
      detail: detailOf(code, message, details),
    };
  if (details.reason === "ambiguous_route")
    return {
      title: "这份配置有几条连接用同一个密钥，分不清要动哪一条，没有做任何改动",
      next: "到「MCP 连接」里，按连接一条一条允许或收回。",
      detail: detailOf(code, message, details),
    };
  if (code === "not_found" && details.reason === "backup_expired")
    return {
      title: "那次写入的备份已经到期，退不回去了",
      next: `${plainText(message)}。`,
      detail: detailOf(code, message, details),
    };
  if (code === "not_found" && typeof details.missing_directory === "string")
    return {
      title: `目录 ${oneLine(details.missing_directory)} 现在不在`,
      next: AWAY,
      detail: detailOf(code, message, details),
    };
  if (code === "not_found" && method === "secret.revoke")
    return {
      title: "没有可收回的，没有做任何改动",
      next: "这条连接现在没有允许用密钥，文件里也没有它的密钥。",
    };
  // One place on this machine: which one and what helps is a sentence, not a code.
  const spot =
    typeof details.path === "string" &&
    /[\u4e00-\u9fff]/.test(String(details.reason))
      ? `${details.path}：${plainText(String(details.reason))}。`
      : "";
  if (spot && code === "blocked")
    return {
      title: `${details.target ? title(String(details.target)) : "这份配置"} 现在写不了，没有动它`,
      next: spot,
      detail: detailOf(code, message, details),
    };
  // Of a whole batch: each place, and what helps there.
  const unwritable = details.unwritable as
    { path: string; reason: string }[] | undefined;
  if (code === "blocked" && Array.isArray(unwritable) && unwritable.length)
    return {
      title: "有位置现在写不了，没有做任何改动",
      next: `${unwritable.map((u) => `${u.path}：${plainText(u.reason)}`).join("；")}。处理好再重新预览，或者对它选「留现在的」，其余的照常还原。`,
      detail: detailOf(code, message, details),
    };
  // The write itself went wrong; the files are fine again.
  if (details.rolled_back === true)
    return {
      title: "写到一半没有成功，已经全部退回原样",
      next: spot || (ERRORS[code]?.[1] ?? RELOAD),
      detail: detailOf(code, message, details),
    };
  if (details.finished === true)
    return {
      title: "写入中途出过错，后来已经写完",
      next: RELOAD,
      detail: detailOf(code, message, details),
    };
  const first = details.first as Later[] | undefined;
  if (Array.isArray(first) && first.length)
    return {
      title: `后来还有 ${first.length} 次写入要先撤回，没有做任何改动`,
      next: `${first.length > 1 ? "从最近的一次开始：" : ""}${first
        .slice(0, 3)
        .map((later) => laterText(later, title))
        .join(
          "；",
        )}${first.length > 3 ? `；再往前还有 ${first.length - 3} 次，退完这几次再试会接着列` : ""}。然后再来撤回这一次。`,
      detail: detailOf(code, message, details),
    };
  const holding = details.holding as Holding[] | undefined;
  if (Array.isArray(holding) && holding.length)
    return {
      // A connection that cannot be written says so in the service's own words.
      title: `${/[一-鿿]/.test(message) ? message.split("，")[0] : "有东西挡着，这份代码现在换不了"}，没有做任何改动`,
      next: `${holding
        .map(({ item, path, reason }) => {
          const what = item ? entryText(item, title) : (path ?? "");
          return `${what}：${plainText(reason)}`;
        })
        .join("；")}。先处理这些，再试一次。`,
      detail: detailOf(code, message, details),
    };
  // What waits, or was turned down, keeps the library folder of this machine where it is; so does
  // a place that cannot be seen or an old link, and about those there is nothing to decide.
  if (code === "blocked" && details.checkout && details.commit) {
    const rows = <T,>(value: unknown) =>
      (Array.isArray(value) ? value : []) as T[];
    const end = (text: string) => plainText(text).replace(/。$/, "");
    const ways = [
      ...rows<Unreached>(details.unreachable).map(
        (l) => `${title(l.target)} 的 ${l.path}：${end(l.reason)}`,
      ),
      ...rows<{ path: string; reason: string; next: string }>(
        details.links,
      ).map(
        (l) =>
          `以前装的链接 ${place(l.path)}：${end(l.reason)}。${end(l.next)}`,
      ),
    ];
    const decide = !ways.length || said.includes("sync.decide");
    return {
      title: ways.length
        ? "库里的新版本还没有在这台电脑上生效，所以这一步先不能做，没有做任何改动"
        : "这一步要用库里最新的代码，没有做任何改动",
      next: [
        ways.length > 0 &&
          `${ways.join("；")}。处理好以后再同步一次${decide ? "。" : "就行，不用你决定什么。"}`,
        decide &&
          `${ways.length ? "另外，" : ""}先到「待处理」决定还在等的改动；选过不要的代码，到「同步」的记录里点「重新决定」再同意。然后再试一次。`,
      ]
        .filter(Boolean)
        .join(""),
      detail: detailOf(code, message, details),
    };
  }
  // The library went on and its folder here did not: a sync or an import stopped in between. The
  // service names the place where it can.
  if (code === "blocked" && details.reason === "behind" && details.cause)
    return {
      title: "库里的新内容还没写到这台电脑上，没有做任何改动",
      next: `${plainText(message)}。`,
      detail: detailOf(code, message, details),
    };
  if (
    code === "blocked" &&
    (details.reason === "behind" || Object.keys(details).join() === "commit")
  )
    return {
      title: "上一次同步或收内容进来还没做完，这次没有做任何改动",
      next: "到「同步」点「立即同步」，会接着做完。上次停在收进来的话，照原来的选择再收一次。",
      detail: detailOf(code, message, details),
    };
  // Connections that load the same code were not all named.
  const missing = names(details.missing);
  if (Array.isArray(details.together) && missing.length)
    return {
      title: "这些连接跑的是同一份代码，只能一起决定，没有做任何改动",
      next: `还要一起选上：${missing.map((item) => entryText(item, title)).join("、")}。`,
      detail: detailOf(code, message, details),
    };
  // Targets that could not be composed or rendered after an edit (`details.targets[].message`).
  const brokenTargets = Array.isArray(details.targets)
    ? (details.targets as unknown[]).filter(
        (row): row is TargetProblem =>
          !!row &&
          typeof row === "object" &&
          typeof (row as TargetProblem).target === "string" &&
          typeof (row as TargetProblem).message === "string",
      )
    : [];
  if (code === "blocked" && brokenTargets.length) {
    const [what, next] = targetProblems(brokenTargets, details.reason, title);
    return { title: what, next, detail: detailOf(code, message, details) };
  }
  // Landings that came to use what an earlier write left there.
  const users = names(details.targets).map(title).join("、");
  if (code === "blocked" && users && Array.isArray(details.paths))
    return {
      title: `${users} 也在用那次写入的内容，不能单独退回，没有做任何改动`,
      next: `先把 ${users} 后来的写入退回，再退这一次；或者在库里改成要的样子，再写入。`,
      detail: detailOf(code, message, details),
    };
  const conflicts = details.conflicts as
    { kind: string; targets?: string[] }[] | undefined;
  const others = details.others as Other[] | undefined;
  const mode = conflicts?.find((c) => c.kind === "install_mode");
  if (code === "blocked" && (others?.length || mode?.targets))
    return {
      title: "几份配置共用这个位置，要的不一样，没有做任何改动",
      next: others?.length
        ? `${others.map((o) => otherText(o, title)).join("；")}。${
            others.some((o) => o.state === "kept")
              ? "要换成这个，先到「同步」的记录里对它点「重新跟着更新」，同步一次，再来同意这一项。"
              : "让它们用同一个版本、同一种装法，或者先决定它们在等的改动，再来同意这一项。"
          }`
        : `${mode!.targets!.map(title).join("、")} 读的是同一个位置，要用同一种装法。把它们改成一样的，再试一次。`,
      detail: detailOf(code, message, details),
    };
  const beside = details.beside as Beside[] | undefined;
  if (code === "blocked" && Array.isArray(beside) && beside.length)
    return {
      title: "别的配置也在用同一个文件，定下的内容和这次不一样，没有做任何改动",
      next: `${[...new Set(beside.map(besideText))].join("；")}。`,
      detail: detailOf(code, message, details),
    };
  const versions = details.versions as Version[] | undefined;
  if (code !== "probe_failed" && Array.isArray(versions) && versions.length)
    return {
      title: `${versions.map(versionText).join("，")}，没有做任何改动`,
      next: "写入的方式可能跟着变。重新预览，核对后再继续。",
    };
  const [what, next] = REMOTE[String(details.reason)] ??
    CLOSED[String(details.reason)] ??
    ERRORS[code] ?? ["这一步没有完成", RELOAD];
  if (code === "not_implemented")
    return {
      title: method ? `「${OPERATIONS[method]}」尚未提供` : what,
      next,
    };
  if (code === "permission_denied")
    return {
      title: what,
      next: desktopAvailable
        ? "请更新 Continuo App。"
        : "网页默认只能看库里的内容。需要更多时，重启 Continuo Web 并加上 --allow-admin（读写本机配置）、--allow-writes（保存）或 --allow-network（联网）。",
    };
  return { title: what, next, detail: detailOf(code, message, details) };
}

function names(value: unknown): string[] {
  return Array.isArray(value) ? value.map(String) : [];
}

/** A few of them by name; all are in the detail. */
function some(paths: string[]): string {
  const more = paths.length > 3 ? ` 等 ${paths.length} 个` : "";
  return paths.slice(0, 3).join("、") + more;
}

function detailOf(
  code: string,
  message: string,
  details: Record<string, unknown>,
): string {
  const facts = Object.entries(details)
    .filter(([key]) => !["owner", "what", "binding"].includes(key))
    .map(([key, value]) =>
      Array.isArray(value) && value.every((v) => typeof v !== "object")
        ? `${key}:\n${value.map((v) => `  ${v}`).join("\n")}`
        : `${key}: ${typeof value === "string" ? value : JSON.stringify(value)}`,
    );
  return [`${message} (${code})`, ...facts].join("\n");
}

/** The one way to show a failed call. `retry` adds a button that really does something. */
export function ErrorNotice({
  error,
  retry,
  retryLabel = "重试",
}: {
  error: unknown;
  retry?: () => void;
  retryLabel?: string;
}) {
  const { title, next, detail } = describeError(error, useTitle());
  return (
    <div className="notice error" role="alert">
      <strong>{title}</strong>
      {next && <p>{next}</p>}
      {detail && (
        <details>
          <summary>排查信息</summary>
          <pre>{detail}</pre>
        </details>
      )}
      {retry && (
        <button type="button" onClick={retry}>
          {retryLabel}
        </button>
      )}
    </div>
  );
}

/** For an error of which `outcomeUnknown` holds: what is known, and that nothing is repeated. */
export function Unknown({ error }: { error: unknown }) {
  if (error instanceof ServiceError && error.details.publication === "unknown")
    return <ErrorNotice error={error} />;
  const { detail } = describeError(error);
  return (
    <div className="notice error" role="alert">
      <strong>结果未知：不知道这次改动有没有生效</strong>
      <p>
        可能已经做了一部分，也可能什么都没做。先不要重做：按 ⌘R
        重新读一遍，对照重新读到的状态再决定。
      </p>
      {detail && (
        <details>
          <summary>排查信息</summary>
          <pre>{detail}</pre>
        </details>
      )}
    </div>
  );
}
