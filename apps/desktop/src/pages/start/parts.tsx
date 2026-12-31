/** 第一次打开这几步共用的框子，和「做完没有、现在怎样、接下来点什么」的说法。 */
import { useEffect, useMemo, useRef, type ReactNode } from "react";
import {
  agentName,
  describeError,
  desktopAvailable,
  ErrorNotice,
  outcomeUnknown,
  plain,
  Said,
  ServiceError,
  Unknown,
  useAgents,
  useConnection,
  useShell,
  ConfigNames,
  purposeName,
  useTitle,
  type Method,
} from "../../common";
import { configsOf } from "../../data/configs";
import { Button, Fold, Icon, Logo, Reused, type IconName } from "../../design";
import type { Change } from "./turns";

/** 顶上一条：到哪一步了，右边随时能关掉。`at` 从 1 数，全做完了比步数大。 */
export function Frame({
  names = [],
  at = 0,
  leave,
  onLeave,
  children,
}: {
  names?: string[];
  at?: number;
  leave?: string;
  onLeave?: () => void;
  children: ReactNode;
}) {
  return (
    <div className="start">
      <header className="start-top">
        <span className="brand">
          <Logo />
          Continuo
        </span>
        {names.length > 0 && (
          <ol className="where" aria-label="第几步">
            {names.map((name, index) => (
              <li
                key={name}
                aria-current={index + 1 === at ? "step" : undefined}
              >
                {index + 1 < at ? (
                  <Icon name="check" />
                ) : (
                  <span className="num">{index + 1}</span>
                )}
                {name}
                {index + 1 < at && <span className="vh">（做完了）</span>}
              </li>
            ))}
          </ol>
        )}
        <span className="leave">
          {onLeave && (
            <Button kind="txt" onClick={onLeave}>
              {leave}
            </Button>
          )}
        </span>
      </header>
      {children}
    </div>
  );
}

/** 换了一步，焦点放到标题上，读屏的人知道到了哪里。 */
function Heading({ children }: { children: string }) {
  const at = useRef<HTMLHeadingElement>(null);
  useEffect(() => at.current?.focus({ preventScroll: true }), [children]);
  return (
    <h1 className="say" tabIndex={-1} ref={at}>
      {children}
    </h1>
  );
}

/** 一步一屏：标题、一句话、内容；底下一句现在怎样，和这一步的按钮。`said` 是刚才那一下的结果。 */
export function Body({
  title,
  about,
  said,
  bar,
  children,
}: {
  title: string;
  about?: ReactNode;
  said?: ReactNode;
  bar: ReactNode;
  children?: ReactNode;
}) {
  return (
    <>
      <main className="scroll">
        <div className="mid-col">
          <Heading>{title}</Heading>
          {about && <p className="mid under">{about}</p>}
          <div className="stack">{children}</div>
        </div>
      </main>
      <footer className="bot">
        {said && <section className="scroll">{said}</section>}
        <div>{bar}</div>
      </footer>
    </>
  );
}
export const Now = ({
  mark,
  children,
}: {
  mark?: boolean;
  children?: ReactNode;
}) => (
  <span className={mark ? "grow mark" : "grow sub"} role="status">
    {children}
  </span>
);

/** 整个窗口只有一句话和几扇门：最开始，和全部做完。 */
export const Hello = ({
  title,
  about,
  doors,
  children,
}: {
  title: string;
  about: ReactNode;
  doors: ReactNode;
  children?: ReactNode;
}) => (
  <main className={children ? "scroll hello-more" : "scroll"}>
    <div className="hello">
      <div>
        <Heading>{title}</Heading>
        <p className="lead under">{about}</p>
      </div>
      <div>{doors}</div>
      {children}
    </div>
  </main>
);
export const Door = ({
  icon,
  title,
  onClick,
  children,
}: {
  icon: IconName;
  title: string;
  onClick: () => void;
  children: ReactNode;
}) => (
  <button type="button" className="door" onClick={onClick}>
    <Icon name={icon} size="l" />
    <span>
      <b>{title}</b>
      <span className="mid">{children}</span>
    </span>
    <Icon name="right" />
  </button>
);

/** 每一条都写给人看：在终端里做过的，回来点这个。 */
export function Recheck() {
  const { refresh, refreshing } = useShell();
  return (
    <Button disabled={refreshing} onClick={refresh}>
      {refreshing ? "正在检查…" : "做完了，重新检查"}
    </Button>
  );
}

/** 刚才那一下怎么收场的，现在到底怎样。`now` 只写读回来的，不猜。 */
export function Ended({
  change,
  now,
  retry,
}: {
  change: Change;
  now: ReactNode;
  retry?: () => void;
}) {
  const { refreshing } = useShell();
  if (!change.end) return null;
  const standing = (
    <p>
      <strong>现在：</strong>
      {refreshing ? "正在重新读取…" : now}
    </p>
  );
  if (change.end === "failed")
    return (
      <Reused>
        {outcomeUnknown(change.error) ? (
          <Unknown error={change.error} />
        ) : (
          <ErrorNotice error={change.error} retry={retry} />
        )}
        {standing}
      </Reused>
    );
  return (
    <div className="block" role="status">
      <div className="tight">
        <strong>
          {change.end === "cancelled"
            ? "没有确认，这一步还没做"
            : change.end === "stale"
              ? "内容变了，请重新看一遍"
              : "这一步要到别处做完"}
        </strong>
        {change.end === "elsewhere" && (
          <p>
            {desktopAvailable
              ? "在终端里做完以后，回到这里点「做完了，重新检查」。"
              : "在 Continuo App 或终端里做完以后，回到这里点「做完了，重新检查」。"}
          </p>
        )}
        {standing}
      </div>
      {change.end === "elsewhere" && (
        <div className="line">
          <Recheck />
        </div>
      )}
    </div>
  );
}
/** 有结果要说时才占地方。 */
export const saidOf = (change: Change, now: ReactNode, retry?: () => void) =>
  change.end && <Ended change={change} now={now} retry={retry} />;

/** 这几个操作现在能不能做。不能时说清楚为什么，页面就不放按钮。 */
export function useMissing(methods: Method[]): ReactNode {
  const { can } = useConnection();
  const states = methods.map(can);
  if (states.includes("not_provided"))
    return <p className="mid">这一步要等后续版本，现在不用处理。</p>;
  if (states.includes("off"))
    return (
      <div className="tight">
        <strong>网页没有开启这一步需要的权限</strong>
        <p className="mid">
          {describeError(new ServiceError("permission_denied", "off")).next}
        </p>
        <p className="mid">也可以改用 Continuo App，做到哪一步都会接着来。</p>
      </div>
    );
  return null;
}

const NEW_WORDS: [RegExp, string][] = [
  [
    /在知识库页「再导入」，把它接进布局/g,
    "去「Agent」里点「接上新装的 agent」",
  ],
  [/布局里/g, "现在用的那一套里"],
  [/(?:接管|交接)(完成)?(以)?后/g, "换完以后"],
  [/(?:接管|交接)前/g, "换之前"],
  [/受影响的(?:落点|配置)/g, "受影响的那几份配置"],
  [/接管|交接/g, "换过去"],
  [/落点/g, "配置"],
  [/知识库那份/g, "库里的那份"],
  [/知识库/g, "库"],
  [/第三方技能/g, "别人写的技能"],
];
const newWords = (text: string) =>
  NEW_WORDS.reduce((all, [from, to]) => all.replace(from, to), text);
/** 核心给的句子，换成这几页的说法。 */
export function Told({ text }: { text: string }) {
  const { text: said, raw } = plain(text);
  return (
    <>
      <Said text={newWords(said)} />
      {raw && <Fold title="详细">{raw}</Fold>}
    </>
  );
}

/** 几条要人自己看的话，前面一个小标题。 */
export function Lines({
  title,
  items,
  mark,
}: {
  title: string;
  items: ReactNode[];
  mark?: boolean;
}) {
  if (!items.length) return null;
  return (
    <section className="block" aria-label={title}>
      <h2 className={mark ? "mark" : undefined}>{title}</h2>
      <ul className="tight dots">
        {items.map((item, index) => (
          <li key={index}>
            {typeof item === "string" ? <Told text={item} /> : item}
          </li>
        ))}
      </ul>
    </section>
  );
}

/** 每份配置叫什么，和别的页面一样是「Claude Code · 工作」。还算不出它怎么用时，用本机服务给的名字。 */
export function Named({ children }: { children: ReactNode }) {
  const { layout, personas } = useAgents();
  const names = useMemo(
    () =>
      new Map(
        configsOf(
          layout?.targets ?? [],
          personas,
          [],
          (set) => purposeName(set),
          agentName,
        )
          .filter((c) => personas.has(c.id))
          .map((c) => [c.id, c.name]),
      ),
    [layout, personas],
  );
  return <ConfigNames.Provider value={names}>{children}</ConfigNames.Provider>;
}
export const useConfigName = useTitle;

/** 滚到这一步里要人看的那一处。 */
export const show = (id: string) =>
  document
    .getElementById(id)
    ?.scrollIntoView?.({ block: "center", behavior: "smooth" });
