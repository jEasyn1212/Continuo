import {
  createContext,
  ReactNode,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";

export type IconName =
  | "workspace"
  | "preset"
  | "overview"
  | "identity"
  | "task"
  | "capability"
  | "mcp"
  | "session"
  | "device"
  | "agents"
  | "sync"
  | "api"
  | "runtime"
  | "arrow"
  | "refresh"
  | "sun"
  | "moon"
  | "chevron"
  | "file"
  | "settings"
  | "panel"
  | "floating"
  | "close"
  | "help"
  | "plus";
const paths: Record<IconName, ReactNode> = {
  workspace: (
    <>
      <path d="M3 7V5a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z" />
      <path d="M8 12h8M8 16h5" />
    </>
  ),
  preset: (
    <>
      <rect x="3" y="3" width="18" height="18" rx="3" />
      <path d="M3 9h18M9 9v12M13 14h4M13 17h4" />
    </>
  ),
  overview: (
    <>
      <rect x="3" y="3" width="7" height="7" rx="1.5" />
      <rect x="14" y="3" width="7" height="7" rx="1.5" />
      <rect x="3" y="14" width="7" height="7" rx="1.5" />
      <rect x="14" y="14" width="7" height="7" rx="1.5" />
    </>
  ),
  identity: (
    <>
      <circle cx="12" cy="8" r="3.5" />
      <path d="M5 21v-2a7 7 0 0 1 14 0v2" />
    </>
  ),
  task: (
    <>
      <rect x="5" y="4" width="14" height="17" rx="2" />
      <path d="M9 4V2h6v2M9 10l2 2 4-4M9 16h6" />
    </>
  ),
  capability: (
    <>
      <path d="m13 2-9 12h7l-1 8 10-13h-7z" />
    </>
  ),
  mcp: (
    <>
      <path d="M8 3v5M16 3v5M5 8h14v3a7 7 0 0 1-14 0zM12 18v4" />
    </>
  ),
  session: (
    <>
      <path d="M21 11a8 8 0 0 1-8 8H6l-4 3V11a9 9 0 0 1 19 0zM7 10h10M7 14h6" />
    </>
  ),
  device: (
    <>
      <rect x="2" y="3" width="20" height="14" rx="2" />
      <path d="M8 21h8M12 17v4" />
    </>
  ),
  agents: (
    <>
      <rect x="4" y="6" width="16" height="14" rx="4" />
      <path d="M12 6V2M1 11v5M23 11v5M9 16h6" />
      <path d="M8 11h.01M16 11h.01" strokeWidth="3" />
    </>
  ),
  sync: (
    <>
      <path d="M20 7H6l3-3M4 17h14l-3 3M20 7v5M4 17v-5" />
    </>
  ),
  api: (
    <>
      <path d="m8 5-6 7 6 7M16 5l6 7-6 7M14 3l-4 18" />
    </>
  ),
  runtime: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="m10 8 6 4-6 4z" />
    </>
  ),
  arrow: <path d="M4 12h16m-6-6 6 6-6 6" />,
  refresh: (
    <>
      <path d="M20 7v5h-5M4 17v-5h5M6.5 5.5A8 8 0 0 1 20 12M4 12a8 8 0 0 0 13.5 6.5" />
    </>
  ),
  sun: (
    <>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5 19 19M19 5l-1.5 1.5M6.5 17.5 5 19" />
    </>
  ),
  moon: <path d="M21 13a9 9 0 0 1-10-10A9 9 0 1 0 21 13z" />,
  chevron: <path d="m9 5 7 7-7 7" />,
  file: (
    <>
      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8zM14 2v6h6M8 13h8M8 17h6" />
    </>
  ),
  plus: <path d="M12 5v14M5 12h14" />,
  settings: (
    <>
      <path d="m9 3-.5 2-2 1-2-.5-2 3 1.5 1.5v3L2.5 15l2 3 2-.5 2 1 .5 2h6l.5-2 2-1 2 .5 2-3-1.5-1.5v-3L21.5 9l-2-3-2 .5-2-1L15 3z" />
      <circle cx="12" cy="12" r="3" />
    </>
  ),
  panel: (
    <>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="M9 4v16M13 9h4M13 13h4" />
    </>
  ),
  floating: (
    <>
      <circle cx="12" cy="12" r="8" />
      <path d="M9 9h6M9 12h6M9 15h4" />
    </>
  ),
  close: <path d="m6 6 12 12M18 6 6 18" />,
  help: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M9.5 9a2.5 2.5 0 0 1 5 0c0 2-2.5 2-2.5 4M12 16.5h.01" />
    </>
  ),
};
export function Icon({ name, size = 18 }: { name: IconName; size?: number }) {
  return (
    <svg
      className="ui-icon"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {paths[name]}
    </svg>
  );
}

/** Auxiliary guidance stays out of the document flow; keyboard and touch users can open it too. */
export function HelpTip({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  const id = useId(),
    trigger = useRef<HTMLButtonElement>(null),
    tip = useRef<HTMLDivElement>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const [open, setOpen] = useState(false),
    [position, setPosition] = useState({ left: 8, top: 8 });
  const show = () => {
    clearTimeout(timer.current);
    setOpen(true);
  };
  const hide = () => {
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setOpen(false), 150);
  };
  useEffect(() => () => clearTimeout(timer.current), []);
  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      if (!trigger.current || !tip.current) return;
      const anchor = trigger.current.getBoundingClientRect(),
        box = tip.current.getBoundingClientRect();
      setPosition({
        left: Math.max(
          8,
          Math.min(anchor.left, window.innerWidth - box.width - 8),
        ),
        top: Math.max(
          8,
          anchor.bottom + box.height + 8 <= window.innerHeight
            ? anchor.bottom + 8
            : anchor.top - box.height - 8,
        ),
      });
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        clearTimeout(timer.current);
        setOpen(false);
      }
    };
    const outside = (event: PointerEvent) => {
      if (
        !trigger.current?.contains(event.target as Node) &&
        !tip.current?.contains(event.target as Node)
      )
        setOpen(false);
    };
    document.addEventListener("keydown", escape, true);
    document.addEventListener("pointerdown", outside);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
      document.removeEventListener("keydown", escape, true);
      document.removeEventListener("pointerdown", outside);
    };
  }, [open]);
  return (
    <>
      <button
        ref={trigger}
        type="button"
        className="help-tip-trigger"
        aria-label={`${label}说明`}
        aria-describedby={open ? id : undefined}
        aria-expanded={open}
        onMouseEnter={show}
        onMouseLeave={hide}
        onFocus={show}
        onBlur={hide}
        onClick={() => {
          clearTimeout(timer.current);
          setOpen(true);
        }}
      >
        <Icon name="help" size={15} />
      </button>
      {open &&
        createPortal(
          <div
            ref={tip}
            id={id}
            role="tooltip"
            className="help-tip"
            style={position}
            onMouseEnter={show}
            onMouseLeave={hide}
          >
            {children}
          </div>,
          trigger.current?.closest("dialog[open]") ?? document.body,
        )}
    </>
  );
}

export function PageTitle({
  title,
  help,
}: {
  title: string;
  help?: ReactNode;
}) {
  return (
    <div className="page-title">
      <h1>{title}</h1>
      {help && <HelpTip label={title}>{help}</HelpTip>}
    </div>
  );
}
const PageActionContext = createContext<HTMLDivElement | null>(null);
/** A module owns one header; nested panels contribute their live actions to it. */
export function ModulePage({
  title,
  help,
  tabs,
  className = "",
  children,
}: {
  title: string;
  help: ReactNode;
  tabs: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  const [slot, setSlot] = useState<HTMLDivElement | null>(null);
  return (
    <PageActionContext.Provider value={slot}>
      <div className={`module-page ${className}`}>
        <header className="compact-page-header">
          <PageTitle title={title} help={help} />
          <div className="page-tabs">{tabs}</div>
          <div className="page-actions" ref={setSlot} aria-label="页面操作" />
        </header>
        {children}
      </div>
    </PageActionContext.Provider>
  );
}
export function PageActions({ children }: { children: ReactNode }) {
  const slot = useContext(PageActionContext);
  return slot ? (
    createPortal(children, slot)
  ) : (
    <div className="compact-panel-actions">{children}</div>
  );
}
export function useTheme() {
  const [theme, setTheme] = useState<"light" | "dark">(() => {
    try {
      return localStorage.getItem("continuo.theme") === "dark"
        ? "dark"
        : "light";
    } catch {
      return "light";
    }
  });
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    try {
      localStorage.setItem("continuo.theme", theme);
    } catch {
      /* App storage may be unavailable. */
    }
  }, [theme]);
  return {
    theme,
    toggleTheme: () => setTheme((t) => (t === "light" ? "dark" : "light")),
  };
}
export function Tabs<T extends string>({
  items,
  value,
  onChange,
  label,
  disabled,
}: {
  items: { value: T; label: string }[];
  value: T;
  onChange: (value: T) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <div className="ui-tabs" role="tablist" aria-label={label}>
      {items.map((item, index) => (
        <button
          key={item.value}
          role="tab"
          aria-selected={value === item.value}
          tabIndex={value === item.value ? 0 : -1}
          disabled={disabled}
          onClick={() => onChange(item.value)}
          onKeyDown={(event) => {
            const direction =
              event.key === "ArrowRight"
                ? 1
                : event.key === "ArrowLeft"
                  ? -1
                  : 0;
            const next = direction
              ? (index + direction + items.length) % items.length
              : event.key === "Home"
                ? 0
                : event.key === "End"
                  ? items.length - 1
                  : -1;
            if (next < 0) return;
            event.preventDefault();
            // Focus only; activation still uses the guarded onChange path, so an
            // unsaved draft can cancel the tab change without being discarded.
            (
              event.currentTarget.parentElement?.children[
                next
              ] as HTMLButtonElement
            )?.focus();
            onChange(items[next].value);
          }}
        >
          {item.label}
        </button>
      ))}
    </div>
  );
}
