import type { AriaRole, CSSProperties, KeyboardEvent, ReactNode } from "react";
import { Icon } from "./Icon";

/** 列表里上下键换行，到顶再按就回到搜索框。放在行外面的盒子上，行上写 `data-row`。 */
export function rowKeys(event: KeyboardEvent<HTMLElement>) {
  const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
  if (!step) return;
  const rows = [
    ...event.currentTarget.querySelectorAll<HTMLElement>("[data-row]"),
  ];
  const at = rows.indexOf(document.activeElement as HTMLElement);
  if (at < 0) return;
  event.preventDefault();
  if (at + step < 0)
    document.querySelector<HTMLElement>("[data-find]")?.focus();
  else rows[Math.min(at + step, rows.length - 1)].focus();
}

/** 页名一行：名字、数量、右边的动作。`count` 读不到时不要写数字。 */
export function Title({
  children,
  count,
  end,
}: {
  children: ReactNode;
  count?: ReactNode;
  end?: ReactNode;
}) {
  return (
    <div className="title">
      <h1 tabIndex={-1}>{children}</h1>
      {count !== undefined && <span className="count">{count}</span>}
      {end && <span className="end">{end}</span>}
    </div>
  );
}

/** 版式①：左边列表一直在，右边打开一条。`wide` 给两行高的列表。 */
export function Split({
  label,
  head,
  list,
  detail,
  detailLabel,
  wide,
  flow,
}: {
  label: string;
  head: ReactNode;
  list: ReactNode;
  detail: ReactNode;
  detailLabel: string;
  wide?: boolean;
  /** 要人做决定的页：按钮跟在内容后面，不贴窗口底。`wide` 不限宽。 */
  flow?: boolean | "wide";
}) {
  return (
    <div className={wide ? "split wide" : "split"}>
      <section className="list" aria-label={label}>
        <div className="head">{head}</div>
        <div className="body scroll" data-rows onKeyDown={rowKeys}>
          {list}
        </div>
      </section>
      <section
        className={`pane ${flow ? "flow" : ""} ${flow === "wide" ? "wide" : ""}`}
        aria-label={detailLabel}
      >
        {detail}
      </section>
    </div>
  );
}

/** 版式②③：整页。`bar` 是页名和筛选，或者条目页头；`body` 滚动。 */
export function Page({
  bar,
  children,
  foot,
}: {
  bar?: ReactNode;
  children: ReactNode;
  foot?: ReactNode;
}) {
  return (
    <div className="page">
      {bar && <div className="bar">{bar}</div>}
      <div className="body scroll">{children}</div>
      {foot}
    </div>
  );
}

/** 页头最上面的返回：`<Back href={to("skills")}>技能</Back>`。写去哪，不写「返回」。 */
export const Back = ({
  href,
  children,
}: {
  href: string;
  children: string;
}) => (
  <a className="crumb" href={href} aria-label={`回到${children}`}>
    <Icon name="left" />
    {children}
  </a>
);

/**
 * 条目页头：名字，下面一句话说清楚，右边最多一个切换、一个主按钮、一个「⋯」。
 * `name` 不是字时（例如正在改标题的输入框）自己带样式和名字。
 */
export function Head({
  back,
  name,
  mono,
  children,
  end,
}: {
  /** 返回哪里，用 `<Back>`。 */
  back?: ReactNode;
  name: ReactNode;
  mono?: boolean;
  children?: ReactNode;
  end?: ReactNode;
}) {
  return (
    <header className="dh">
      {back}
      <div className="line top">
        <div className="grow">
          {typeof name === "string" ? (
            <h1 className={mono ? "name mono" : "name"} tabIndex={-1}>
              {name}
            </h1>
          ) : (
            name
          )}
          {children}
        </div>
        {end}
      </div>
    </header>
  );
}

/** 页头下面或内容上面的一条：文件名、什么时候用、这条连接还差什么。 */
export const Strip = ({ children }: { children: ReactNode }) => (
  <div className="strip">{children}</div>
);

/** 分组名和它的数量。`due`：这一组等你处理。 */
export function Group({
  title,
  count,
  due,
  children,
}: {
  title: ReactNode;
  count?: number;
  due?: boolean;
  children: ReactNode;
}) {
  return (
    <div>
      <h2 className={due ? "group due" : "group"}>
        {title}
        {count !== undefined && <span className="n">{count}</span>}
      </h2>
      {children}
    </div>
  );
}

/** 表格的外框。列宽在页面自己的样式里写 `--cols`，行用 `className="tr"` 加 `data-row`。 */
export function Table({
  className,
  head,
  children,
}: {
  className: string;
  head: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className={`tbl ${className}`} data-rows onKeyDown={rowKeys}>
      <div className="tr th">{head}</div>
      {children}
    </div>
  );
}

/** 名字和值，一行一对。 */
export function Facts({
  items,
}: {
  items: ([ReactNode, ReactNode] | false | null | undefined)[];
}) {
  return (
    <dl className="kv">
      {items.map(
        (item, index) =>
          item && (
            <div key={index} style={{ display: "contents" }}>
              <dt>{item[0]}</dt>
              <dd>{item[1]}</dd>
            </div>
          ),
      )}
    </dl>
  );
}

/** 版式④：设置里的一节和一行。 */
export function Part({
  title,
  end,
  note,
  children,
}: {
  title: ReactNode;
  end?: ReactNode;
  note?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="part">
      <div className="line">
        <h2 className="h grow">{title}</h2>
        {end}
      </div>
      {children}
      {note && <p className="note">{note}</p>}
    </section>
  );
}
export function Setting({
  name,
  about,
  top,
  children,
}: {
  name: ReactNode;
  about?: ReactNode;
  top?: boolean;
  children?: ReactNode;
}) {
  return (
    <div className={top ? "set top" : "set"}>
      <div>
        <p className="firm wrap">{name}</p>
        {about && <p className="sub wrap">{about}</p>}
      </div>
      <div className="line">{children}</div>
    </div>
  );
}

/** 包住直接拿来用的公用逻辑组件（放行清单、变量表单等），让它们跟新界面一个样子。 */
export const Reused = ({
  children,
  role,
}: {
  children: ReactNode;
  role?: AriaRole;
}) => (
  <div className="reused block" role={role}>
    {children}
  </div>
);

/** 几行灰条，按真实的行高画。`cols`：表格，每行两段。 */
export function Bones({
  rows = 12,
  cols,
  label = "正在读取",
}: {
  rows?: number;
  cols?: boolean;
  label?: string;
}) {
  const width = (n: number) => ({ width: n }) satisfies CSSProperties;
  return (
    <div className="bones" role="status" aria-label={label}>
      {Array.from({ length: rows }, (_, i) => (
        <div key={i}>
          <span className="bone" style={width(90 + ((i * 47) % 70))} />
          {cols && (
            <span className="bone" style={width(200 + ((i * 83) % 220))} />
          )}
        </div>
      ))}
    </div>
  );
}
/** 空：一句话说这里放什么，再给一两个按钮。 */
export function Empty({
  title,
  children,
  actions,
}: {
  title: string;
  children?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="empty">
      <h2>{title}</h2>
      {children && <p>{children}</p>}
      {actions && <div className="line">{actions}</div>}
    </div>
  );
}
