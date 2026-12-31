import {
  createContext,
  useContext,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  call,
  confirmLocally,
  desktopAvailable,
  NeedsLocalConfirmation,
  ServiceError,
  type ConfirmationRequest,
} from "../api";
import { OPERATIONS, terminalCommand, type Method } from "../operations";
import { agentName, purposeName, useNames, useTitle } from "./agents";
import { CopyLine } from "./CopyLine";
import type { Effect, FileSummary } from "./changes";
import { Effects, effectWords } from "./EffectGroups";
import { describeError } from "./errors";
import { FileList } from "./FileTree";
import { Modal } from "./Modal";
import { oneLine } from "./visible";

type Params = Record<string, unknown>;

/** How a change ended. `cancelled`, `stale` and `elsewhere` changed nothing. */
export type LocalOutcome<T> =
  | { status: "done"; data: T }
  /** Closed before confirming, or refused in the native dialog or by macOS. Already told. */
  | { status: "cancelled" }
  /** The plan changed: load the preview again and let the person look at it. Already told. */
  | { status: "stale" }
  /** Has to be done in the App or a terminal. Already told. */
  | { status: "elsewhere" }
  /** Show it with `ErrorNotice` and read again: a step before the failure may have been kept. */
  | { status: "failed"; error: unknown };

type RunLocal = <T>(
  method: Method,
  params?: Params,
) => Promise<LocalOutcome<T>>;
const ConfirmContext = createContext<RunLocal | null>(null);

/**
 * Parameters that say which preview or version the person looked at. Sending the same one again
 * can only fail again: the page has to read anew.
 */
const SEEN = ["plan", "preview", "version", "expected", "items"];

/**
 * Operations core asks a value for after the confirmation, in the App's own native window: a
 * secret or a passphrase never goes through this page.
 */
const TYPED: Partial<Record<Method, string>> = {
  "secret.set": "密钥的值",
  "recovery.create": "恢复口令",
};

type View = { step: number } & (
  | { kind: "review"; request: ConfirmationRequest; params: Params }
  | { kind: "waiting"; request: ConfirmationRequest; params: Params }
  | { kind: "elsewhere"; request: ConfirmationRequest; params: Params }
  | { kind: "refused"; method: Method; error: unknown }
  | { kind: "stale"; method: Method; error: unknown }
);

/**
 * The only way a page makes a change. It calls the operation; when core wants a local
 * confirmation it shows core's own summary, effects and code, and in the App hands over to the
 * native dialog (and macOS for the device owner). A browser can never confirm: it shows the same
 * request and where to do it instead. Several confirmations in a row (`repo.join`) are followed.
 */
export function useLocalAction(): RunLocal {
  const run = useContext(ConfirmContext);
  if (!run) throw new Error("LocalConfirmation is missing");
  return run;
}

/** Owns the confirmation dialog. Part of the shell. */
export function LocalConfirmation({ children }: { children: ReactNode }) {
  const [view, setView] = useState<View | null>(null);
  const answer = useRef<((go: boolean) => void) | null>(null);
  const running = useRef(false);

  const run = useMemo<RunLocal>(() => {
    const ask = (next: View) => {
      setView(next);
      return new Promise<boolean>((resolve) => (answer.current = resolve));
    };
    async function steps<T>(
      method: Method,
      params: Params,
    ): Promise<LocalOutcome<T>> {
      let step = 1;
      let send = () => call<T>(method, params);
      for (;;) {
        try {
          return { status: "done", data: await send() };
        } catch (error) {
          if (error instanceof NeedsLocalConfirmation) {
            const { request } = error;
            if (!desktopAvailable || !request.binding) {
              await ask({ kind: "elsewhere", step, request, params });
              return { status: "elsewhere" };
            }
            if (!(await ask({ kind: "review", step, request, params })))
              return { status: "cancelled" };
            setView({ kind: "waiting", step, request, params });
            step++;
            send = () => confirmLocally<T>(request, params);
            continue;
          }
          const code = error instanceof ServiceError ? error.code : "";
          if (
            ["confirmation_declined", "needs_local_confirmation"].includes(code)
          ) {
            if (!(await ask({ kind: "refused", step, method, error })))
              return { status: "cancelled" };
          } else if (
            ["confirmation_stale", "plan_changed", "probe_failed"].includes(
              code,
            )
          ) {
            const again = await ask({ kind: "stale", step, method, error });
            if (!again || SEEN.some((key) => params[key]))
              return { status: "stale" };
          } else return { status: "failed", error };
          setView(null);
          step = 1;
          send = () => call<T>(method, params);
        }
      }
    }
    return async (method, params = {}) => {
      if (running.current)
        return {
          status: "failed",
          error: new ServiceError("busy", "another change is waiting"),
        };
      running.current = true;
      try {
        return await steps(method, params);
      } finally {
        running.current = false;
        answer.current = null;
        setView(null);
      }
    };
  }, []);

  return (
    <ConfirmContext.Provider value={run}>
      {children}
      {view && (
        <div className="ui asking">
          <ConfirmDialog
            key={`${view.kind}-${view.step}`}
            view={view}
            answer={(go) => answer.current?.(go)}
          />
        </div>
      )}
    </ConfirmContext.Provider>
  );
}

function ConfirmDialog({
  view,
  answer,
}: {
  view: View;
  answer: (go: boolean) => void;
}) {
  const titleOf = useTitle();
  const entryOf = useNames();
  const close = (label: string) => (
    <button type="button" data-autofocus onClick={() => answer(false)}>
      {label}
    </button>
  );
  if (view.kind === "refused" || view.kind === "stale") {
    const { title, next } = describeError(view.error);
    return (
      <Modal
        title={OPERATIONS[view.method]}
        role="alertdialog"
        onCancel={() => answer(false)}
        actions={
          <>
            {close("关闭")}
            <button
              type="button"
              className="primary"
              onClick={() => answer(true)}
            >
              {view.kind === "stale" ? "重新预览" : "再试一次"}
            </button>
          </>
        }
      >
        <p>
          <strong>{title}。</strong>
          {next}
        </p>
      </Modal>
    );
  }
  const { request } = view;
  const name = actionTitle(request, view.params, titleOf, entryOf);
  const typed = TYPED[request.method];
  if (view.kind === "waiting")
    return (
      <Modal
        title={`等你确认「${name}」`}
        // The native dialog is in front; its own cancel button is the way out.
        onCancel={() => {}}
        actions={<span className="muted">确认或取消后，这里会自动关闭</span>}
      >
        <p role="status">
          请看 Continuo 弹出的系统对话框，核对确认码 <Code request={request} />
          ，一致再点「确认」。
          {request.assurance === "owner" &&
            "随后 macOS 会要求 Touch ID 或登录密码，那里也应显示同一个确认码。"}
          {typed && `最后在 Continuo 弹出的小窗口里输入${typed}。`}
        </p>
      </Modal>
    );
  if (view.kind === "elsewhere") {
    const command = terminalCommand(request.method, view.params);
    return (
      <Modal
        title={
          desktopAvailable
            ? `「${name}」要在终端里做`
            : `「${name}」不能在浏览器里确认`
        }
        onCancel={() => answer(false)}
        actions={close("知道了")}
      >
        <Request request={request} />
        <p>
          <strong>还没有做任何改动。</strong>
          {desktopAvailable
            ? "这一步现在只能在终端里做。请把下面这行粘贴到终端运行。"
            : command
              ? "请打开 Continuo App 做同样的操作，或者把下面这行粘贴到终端运行，在那里核对确认。"
              : "请打开 Continuo App 做同样的操作。"}
        </p>
        {command && <CopyLine text={command} />}
      </Modal>
    );
  }
  return (
    <Modal
      title={view.step > 1 ? `「${name}」还有第 ${view.step} 步要确认` : name}
      onCancel={() => answer(false)}
      actions={
        <>
          {close("取消")}
          <button
            type="button"
            className="primary"
            onClick={() => answer(true)}
          >
            去确认
          </button>
        </>
      }
    >
      <Request request={request} />
      <p className="muted">
        点「去确认」后会弹出系统对话框，在那里点「确认」才会执行。
        {request.assurance === "owner" &&
          "这次改动风险较高，还需要 Touch ID 或这台 Mac 的登录密码。"}
        {typed &&
          `确认之后会再弹出一个小窗口，在那里输入${typed}。输入的内容不经过这个页面，也不显示出来。`}
      </p>
    </Modal>
  );
}

function Code({ request }: { request: ConfirmationRequest }) {
  return <code className="confirm-code">{request.code}</code>;
}

/** 按这件事本身起标题，不说「保存条目」「决定一项改动」这类笼统话。 */
function actionTitle(
  request: ConfirmationRequest,
  params: Params,
  configName: (target: string) => string,
  entryName: (kind: string | null, id: string) => string,
): string {
  const str = (key: string) =>
    typeof params[key] === "string" ? params[key] : "";
  const id = str("id");
  const kind = str("kind") || null;
  const label = (k: string | null, i: string) => oneLine(entryName(k, i));
  switch (request.method) {
    case "library.write": {
      if (kind === "set") return "保存给谁用";
      if (kind === "layout" && id) return `保存「${label("layout", id)}」`;
      const from = str("from");
      const path = str("path");
      if (id && from && path)
        return `把 ${label("skill", id)} 里的 ${oneLine(from)} 改名`;
      if (id) {
        const fresh = request.summary[0]?.startsWith("新建");
        return `${fresh ? "新建" : "保存"} ${label(kind, id)}`;
      }
      return OPERATIONS[request.method];
    }
    case "library.delete": {
      const path = str("path");
      if (id && path) return `从 ${label("skill", id)} 里删掉 ${oneLine(path)}`;
      return id ? `删掉 ${label(kind, id)}` : OPERATIONS[request.method];
    }
    case "library.rename_id": {
      const next = str("new_id");
      return id && next
        ? `把 ${label(kind, id)} 改名为 ${oneLine(next)}`
        : OPERATIONS[request.method];
    }
    case "library.encrypt":
      return id ? `加密 ${label(kind, id)}` : OPERATIONS[request.method];
    case "vendor.add": {
      const skills = Array.isArray(params.skills)
        ? (params.skills as { id?: string }[])
            .map((s) => (typeof s?.id === "string" ? oneLine(s.id) : ""))
            .filter(Boolean)
        : [];
      if (skills.length === 1) return `添加 ${skills[0]}`;
      if (skills.length > 1)
        return `添加 ${skills[0]} 等 ${skills.length} 个技能`;
      return OPERATIONS[request.method];
    }
    case "vendor.update":
      return id ? `更新 ${label("skill", id)}` : OPERATIONS[request.method];
    case "sync.decide": {
      const subject = decideSubject(request, params, entryName);
      if (!subject) return OPERATIONS[request.method];
      const decision = str("decision");
      if (decision === "revoke") return `不要 ${subject.name} 的这次改动`;
      if (decision === "defer") return `先把 ${subject.name} 放着`;
      if (subject.verb === "移除") return `拿掉 ${subject.name}`;
      return `把 ${subject.name} 换成新的`;
    }
    case "local.apply": {
      const target = str("target");
      return target ? `写进 ${configName(target)}` : OPERATIONS[request.method];
    }
    case "local.rollback": {
      const target = str("target");
      return target
        ? `退回 ${configName(target)} 的写入`
        : OPERATIONS[request.method];
    }
    case "local.reclaim": {
      const target = str("target");
      return target
        ? `处理 ${configName(target)} 的本机改动`
        : OPERATIONS[request.method];
    }
    case "secret.grant": {
      const entry = str("entry");
      return entry
        ? `允许 ${label("mcp", entry)} 用密钥`
        : OPERATIONS[request.method];
    }
    case "secret.grant_again": {
      const n = Array.isArray(params.items) ? params.items.length : 0;
      return n ? `允许这 ${n} 条连接用密钥` : OPERATIONS[request.method];
    }
    case "secret.revoke": {
      const entry = str("entry");
      return entry
        ? `不再允许 ${label("mcp", entry)} 用密钥`
        : OPERATIONS[request.method];
    }
    default:
      return OPERATIONS[request.method];
  }
}

function decideSubject(
  request: ConfirmationRequest,
  params: Params,
  entryName: (kind: string | null, id: string) => string,
): { name: string; verb: string } | null {
  const entries: { verb: string; name: string }[] = [];
  for (const line of request.summary) {
    const m =
      /^(更新|新装|移除|换个位置，内容不变：|重新写入)(?:配置 [^\s]+ 的)?(?:每次对话都读的文字|用到再读的文字|技能|\s*MCP 连接)「([^」]+)」/.exec(
        line,
      );
    if (m) entries.push({ verb: m[1], name: oneLine(m[2]) });
  }
  const real = entries.filter((e) => e.verb !== "重新写入");
  const picked = real.length ? real : entries;
  if (picked.length) {
    const names = [...new Set(picked.map((e) => e.name))];
    return {
      verb: picked[0].verb,
      name: names.length > 1 ? `${names[0]} 等 ${names.length} 项` : names[0],
    };
  }
  const raw: string[] = [];
  if (typeof params.item === "string") raw.push(params.item);
  if (Array.isArray(params.items))
    for (const row of params.items)
      if (typeof (row as { item?: unknown })?.item === "string")
        raw.push((row as { item: string }).item);
  if (!raw.length) return null;
  const names = [
    ...new Set(
      raw.map((item) => {
        const [, slot, ...rest] = item.split(":");
        return rest.length
          ? oneLine(entryName(slot, rest.join(":")))
          : oneLine(item);
      }),
    ),
  ];
  return {
    verb: "更新",
    name: names.length > 1 ? `${names[0]} 等 ${names.length} 项` : names[0],
  };
}

/** 核对框正文按第 5 节换成人话：换掉配置英文名、隐藏短提交号（完整留给详情）、去掉旧术语。 */
function humanizeSummary(
  line: string,
  configName: (target: string) => string,
  entryName: (kind: string | null, id: string) => string,
): string {
  const setLabel = (set: string) =>
    set === "common" ? "全部" : purposeName(set, entryName("set", set));
  let text = line;
  // 1) 版本号换走（完整原句留在「详情」里）
  text = text.replace(
    /^(?:知识库|库)(?:目录|文件夹)从版本 [0-9a-f]{7,40} (换|退回)到 [0-9a-f]{7,40}，/,
    (_, how) =>
      how === "退回" ? "库文件夹会退回旧版本，" : "库文件夹会换到新版本，",
  );
  text = text.replace(/（版本 [0-9a-f]{7,40}）/g, "");
  text = text.replace(/从那里加载代码/g, "从那里取代码");

  // 2) 分组 / 组合按第 5 节换
  text = text.replace(
    /^先不放进任何分组，还没有 agent 会用到$/,
    "先不给 agent 用",
  );
  text = text.replace(
    /^放进分组「([^」]+)」，给用这个分组的所有 agent$/,
    (_, set: string) =>
      set === "common" ? "给全部 agent 用" : `给「${setLabel(set)}」配置用`,
  );
  text = text.replace(
    /^放进分组「([^」]+)」，只给 (.+)$/,
    (_, set: string, who: string) => {
      const agents = who.split("、").map(agentName).join("、");
      return set === "common"
        ? `只给 ${agents} 用`
        : `只给「${setLabel(set)}」里的 ${agents} 用`;
    },
  );
  text = text.replace(
    /^这些分组在用它，会一起改：(.+)$/,
    (_, sets: string) =>
      `给谁用的设置会一起改：${sets.split("、").map(setLabel).join("、")}`,
  );

  // 3) 配置英文名换成「Claude Code · 工作」
  text = text.replace(
    /(受影响的配置|算不出影响的配置|一起接受|共 \d+ 份配置)：(.+)$/,
    (_, head: string, list: string) =>
      `${head}：${list.split("、").map(configName).join("、")}`,
  );
  text = text.replace(
    /(落点|配置) ([^\s，。；：、]+)(?=[ 的里，。；：]|$)/g,
    (whole, kind: string, target: string) => {
      const named = configName(target);
      if (named !== target) return named;
      return kind === "落点" ? `配置 ${target}` : whole;
    },
  );

  // 4) 其余旧词按第 5 节换，不碰引号里的条目名和路径
  text = text.replace(
    /「[^」]*」|`[^`]*`|(?:~?\/|https?:\/\/)[^\s，。；）]+|知识库目录|知识库文件夹|知识库|落点|接管|私有仓(?!库)/g,
    (word) => {
      switch (word) {
        case "知识库目录":
        case "知识库文件夹":
          return "库文件夹";
        case "知识库":
          return "库";
        case "落点":
          return "配置";
        case "接管":
          return "交接";
        case "私有仓":
          return "私有仓库";
        default:
          return word;
      }
    },
  );
  return text;
}

const LOADS_RE =
  /^连接「([^」]+)」会从(?:知识库|库)(?:目录|文件夹)加载代码(?:，从版本 [0-9a-f]{7,40} 到 [0-9a-f]{7,40})? 有 (\d+) 个文件变了：(.+)$/;

/** 把影响里的短提交号收进「详情」，把多条「从库里取同一份代码」的连接合说成一条（不漏任何连接名与文件）。 */
function humanizeEffects(effects: Effect[]): {
  shown: Effect[];
  changed: boolean;
} {
  let changed = false;
  const out: Effect[] = [];
  const merged = new Map<
    string,
    { index: number; connections: string[]; count: string; files: string }
  >();
  for (const effect of effects) {
    const m = LOADS_RE.exec(effect.detail);
    if (effect.kind === "executable_content" && m) {
      changed = true;
      const [, conn, count, files] = m;
      const key = `${count}\0${files}`;
      const existing = merged.get(key);
      if (existing) {
        if (!existing.connections.includes(conn))
          existing.connections.push(conn);
        const names = existing.connections.map((c) => `「${c}」`).join("");
        out[existing.index] = {
          kind: effect.kind,
          detail: `连接${names}会从库文件夹取代码，有 ${existing.count} 个文件变了：${existing.files}`,
        };
      } else {
        const index = out.length;
        merged.set(key, { index, connections: [conn], count, files });
        out.push({
          kind: effect.kind,
          detail: `连接「${conn}」会从库文件夹取代码，有 ${count} 个文件变了：${files}`,
        });
      }
      continue;
    }
    let detail = effect.detail
      .replace(/，从版本 [0-9a-f]{7,40} 到 [0-9a-f]{7,40} /g, "，")
      .replace(/（版本 [0-9a-f]{7,40}）/g, "")
      .replace(/知识库目录/g, "库文件夹");
    const dupPath = /（([^（）/]+\/([^（）]+))）$/.exec(detail);
    if (dupPath && detail.slice(0, dupPath.index).includes(dupPath[2]))
      detail = detail.slice(0, dupPath.index);
    if (detail !== effect.detail) changed = true;
    out.push(detail === effect.detail ? effect : { ...effect, detail });
  }
  return { shown: out, changed };
}

/**
 * Core's own request, as text: summary, effects, details and code. A long one starts with core's
 * overview (totals, high-risk effects first, how many are left); the details hold all of it.
 */
function Request({ request }: { request: ConfirmationRequest }) {
  const titleOf = useTitle();
  const entryOf = useNames();
  if (!request.binding) return null;
  const { overview } = request;
  const original = overview?.summary ?? request.summary;
  const summary = original.map((line) =>
    humanizeSummary(line, titleOf, entryOf),
  );
  const rawEffects: Effect[] = (overview?.effects ?? request.effects).map(
    (effect) =>
      "text" in effect ? { kind: effect.kind, detail: effect.text } : effect,
  );
  const { shown: effects, changed: effectsChanged } =
    humanizeEffects(rawEffects);
  const summaryChanged =
    !!overview ||
    summary.some((line, i) => line !== original[i]) ||
    parts(summary).some((part, i) => part !== original[i]);
  return (
    <>
      <Lines lines={summary} more={overview?.summary_more} />
      {effects.length > 0 && (
        <section aria-label="影响">
          <h3>影响</h3>
          {overview?.totals && <p>{effectWords(overview.totals)}</p>}
          <Effects effects={effects} />
          {overview?.effects_more && (
            <p className="muted">{overview.effects_more}</p>
          )}
        </section>
      )}
      <details className="confirm-details">
        <summary>详情</summary>
        {summaryChanged && (
          <Lines lines={request.summary} label="全部要做的事" plain />
        )}
        {(overview || effectsChanged) && request.effects.length > 0 && (
          <section aria-label="全部影响">
            <h3>全部影响</h3>
            <Effects effects={request.effects} />
          </section>
        )}
        <ul>
          {request.details.map((line, index) => (
            <li key={index}>{line}</li>
          ))}
          <li>绑定摘要 {request.binding}</li>
        </ul>
      </details>
      <p>
        确认码 <Code request={request} />
      </p>
    </>
  );
}

const VERBS = {
  新建: "create",
  修改: "modify",
  写入: "modify",
  删除: "remove",
  移除: "remove",
} as const;
/** Core names one file a line; what stands together becomes one tree. Any other line stays. */
function parts(lines: string[]): (string | FileSummary[])[] {
  const all: (string | FileSummary[])[] = [];
  for (const line of lines) {
    const [, verb, path] =
      /^(新建|修改|写入|删除|移除) (.*\/.*)$/.exec(line) ?? [];
    const last = all.at(-1);
    if (!verb) all.push(line);
    else {
      const file = { path, change: VERBS[verb as keyof typeof VERBS] };
      if (Array.isArray(last)) last.push(file);
      else all.push([file]);
    }
  }
  return all;
}

function Lines({
  lines,
  more,
  label = "要做的事",
  plain,
}: {
  lines: string[];
  more?: string | null;
  label?: string;
  /** Core's words as they are, whole paths included. */
  plain?: boolean;
}) {
  if (lines.length === 0) return null;
  return (
    <ul className="confirm-summary" aria-label={label}>
      {(plain ? lines : parts(lines)).map((part, index) => (
        <li key={index}>
          {typeof part === "string" ? part : <FileList files={part} brief />}
        </li>
      ))}
      {more && <li className="muted">{more}</li>}
    </ul>
  );
}
