import {
  useEffect,
  useId,
  useRef,
  useState,
  type AnchorHTMLAttributes,
  type ButtonHTMLAttributes,
  type KeyboardEvent,
  type ReactNode,
  type Ref,
} from "react";
import { Icon, type IconName } from "./Icon";

/**
 * `pri` 主按钮，一块地方只有一个；`sec` 细边；`txt` 蓝字，给取消、放弃、返回和行尾动作。
 * 没有红色的按钮。只有图标时必须给 `aria-label`。
 */
export function Button({
  kind = "sec",
  icon,
  children,
  className = "",
  ref,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  kind?: "pri" | "sec" | "txt";
  icon?: IconName;
  ref?: Ref<HTMLButtonElement>;
}) {
  return (
    <button
      ref={ref}
      type="button"
      className={`btn ${kind} ${icon && !children ? "ico" : ""} ${className}`}
      {...rest}
    >
      {icon && <Icon name={icon} />}
      {children}
    </button>
  );
}

/** 夹在字里、点了就做一件事的蓝字。换页用 `<a className="link" href={to(…)}>`。 */
export const TextButton = ({
  className = "",
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement>) => (
  <button type="button" className={`link ${className}`} {...rest} />
);
/** 打开外部网页。 */
export const Out = ({
  children,
  ...rest
}: AnchorHTMLAttributes<HTMLAnchorElement>) => (
  <a className="link" target="_blank" rel="noopener noreferrer" {...rest}>
    {children}
  </a>
);

/** 2 到 4 个互斥的看法。`value` 可以是 `null`：哪个都不是。 */
export function Segmented<T extends string>({
  label,
  value,
  options,
  onChange,
  disabled,
}: {
  label: string;
  value: T | null;
  options: { id: T; text: string; count?: number }[];
  onChange: (id: T) => void;
  disabled?: boolean;
}) {
  const at = options.findIndex((o) => o.id === value);
  function move(event: KeyboardEvent<HTMLDivElement>) {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
    if (!step || disabled) return;
    event.preventDefault();
    const next = (at + step + options.length) % options.length;
    onChange(options[next].id);
    event.currentTarget.querySelectorAll("button")[next].focus();
  }
  return (
    <div className="seg" role="radiogroup" aria-label={label} onKeyDown={move}>
      {options.map(({ id, text, count }, index) => (
        <button
          key={id}
          type="button"
          role="radio"
          aria-checked={id === value}
          tabIndex={index === Math.max(at, 0) ? 0 : -1}
          disabled={disabled}
          onClick={() => id !== value && onChange(id)}
        >
          {text}
          {count !== undefined && <span className="n">{count}</span>}
        </button>
      ))}
    </div>
  );
}

/** 当前页的搜索。按 `/` 聚焦，按下键进列表，Esc 清空。 */
export function Search({
  label,
  value,
  onChange,
  onFocus,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  onFocus?: () => void;
}) {
  return (
    <div className="search">
      <Icon name="search" />
      <input
        className="in"
        type="search"
        data-find
        value={value}
        aria-label={label}
        placeholder={label}
        onFocus={onFocus}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.stopPropagation();
            onChange("");
            event.currentTarget.blur();
          }
          if (event.key === "ArrowDown") {
            event.preventDefault();
            document
              .querySelector<HTMLElement>("[data-rows] [data-row]")
              ?.focus();
          }
        }}
      />
      {!value && <kbd aria-hidden="true">/</kbd>}
    </div>
  );
}

/** 表单里的一行：左边名字，右边控件，下面一句说明。`wrong` 是红字，说怎么改。 */
export function Field({
  label,
  note,
  wrong,
  children,
}: {
  label: ReactNode;
  note?: ReactNode;
  wrong?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="f">
      <span className="lab">{label}</span>
      <div>
        {children}
        {wrong ? (
          <p className="note mark" role="alert">
            {wrong}
          </p>
        ) : (
          note && <p className="note">{note}</p>
        )}
      </div>
    </div>
  );
}

/** 整行能点的单选，下面一句后果。外面放一个 `role="radiogroup"`。 */
export function Choice({
  name,
  title,
  children,
  ...rest
}: {
  name: string;
  title: ReactNode;
  children?: ReactNode;
  checked: boolean;
  disabled?: boolean;
  onChange: () => void;
}) {
  return (
    <label className="opt">
      <input type="radio" className="dot" name={name} {...rest} />
      <span>
        <span className="firm">{title}</span>
        {children && (
          <>
            <br />
            <span className="mid">{children}</span>
          </>
        )}
      </span>
    </label>
  );
}

/** 带字的勾选。只有框时用 `<input type="checkbox" className="box">` 并给 `aria-label`。 */
export function Check({
  children,
  ...rest
}: {
  children: ReactNode;
  checked: boolean;
  disabled?: boolean;
  onChange: () => void;
}) {
  return (
    <label className="opt">
      <input type="checkbox" className="box" {...rest} />
      <span>{children}</span>
    </label>
  );
}

/** 浮层。Esc 或点外面关掉，焦点回到原处。放在 `className="anchor"` 的盒子里。 */
export function Popover({
  label,
  className = "left",
  onClose,
  children,
}: {
  label: string;
  className?: string;
  onClose: () => void;
  children: ReactNode;
}) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const back = document.activeElement;
    (
      box.current!.querySelector<HTMLElement>("[data-autofocus]") ??
      box.current!.querySelector<HTMLElement>("button, input")
    )?.focus();
    return () => {
      if (back instanceof HTMLElement && back.isConnected) back.focus();
    };
  }, []);
  return (
    <>
      <div className="veil" onMouseDown={onClose} />
      <div
        ref={box}
        className={`pop ${className}`}
        role="dialog"
        aria-label={label}
        onKeyDown={(event) => {
          if (event.key !== "Escape") return;
          event.stopPropagation();
          onClose();
        }}
      >
        {children}
      </div>
    </>
  );
}

export type MenuItem =
  | { text: string; onSelect: () => void; disabled?: boolean }
  | "-"
  | false
  | null
  | undefined;
/** 「⋯」。不常用的动作都收在这里；还会再问一次的，名字后面带「…」。 */
export function More({
  label = "更多",
  items,
}: {
  label?: string;
  items: MenuItem[];
}) {
  const [open, setOpen] = useState(false);
  const id = useId();
  const shown = items.filter((item) => !!item);
  if (!shown.length) return null;
  return (
    <span className="anchor">
      <Button
        kind="txt"
        icon="more"
        aria-label={label}
        title={label}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        onClick={() => setOpen(true)}
      />
      {open && (
        <Popover
          label={label}
          className="menu right"
          onClose={() => setOpen(false)}
        >
          <div
            id={id}
            role="menu"
            onKeyDown={(event) => {
              const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
              if (!step) return;
              event.preventDefault();
              const all = [
                ...event.currentTarget.querySelectorAll<HTMLElement>(
                  "button:not(:disabled)",
                ),
              ];
              const at = all.indexOf(document.activeElement as HTMLElement);
              all[(at + step + all.length) % all.length]?.focus();
            }}
          >
            {shown.map((item, index) =>
              item === "-" ? (
                <hr key={index} />
              ) : (
                <button
                  key={index}
                  type="button"
                  role="menuitem"
                  disabled={item.disabled}
                  onClick={() => {
                    setOpen(false);
                    item.onSelect();
                  }}
                >
                  {item.text}
                </button>
              ),
            )}
          </div>
        </Popover>
      )}
    </span>
  );
}
