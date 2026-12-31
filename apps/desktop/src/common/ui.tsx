import { type ReactNode, useEffect, useId, useState } from "react";

export type IconName =
  | "library"
  | "skill"
  | "mcp"
  | "device"
  | "agents"
  | "sync"
  | "refresh"
  | "sun"
  | "moon"
  | "chevron"
  | "note"
  | "plus"
  | "close"
  | "help";
const paths: Record<IconName, ReactNode> = {
  library: (
    <>
      <path d="M3 7V5a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z" />
      <path d="M8 12h8M8 16h5" />
    </>
  ),
  skill: (
    <>
      <path d="m13 2-9 12h7l-1 8 10-13h-7z" />
    </>
  ),
  mcp: (
    <>
      <path d="M8 3v5M16 3v5M5 8h14v3a7 7 0 0 1-14 0zM12 18v4" />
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
  note: (
    <>
      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8zM14 2v6h6M8 13h8M8 17h6" />
    </>
  ),
  plus: <path d="M12 5v14M5 12h14" />,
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

/** A titled block of a page. */
export function Panel({
  title,
  aside,
  children,
}: {
  title: string;
  aside?: ReactNode;
  children: ReactNode;
}) {
  const id = useId();
  return (
    <section className="panel" aria-labelledby={id}>
      <header>
        <h2 id={id}>{title}</h2>
        {aside}
      </header>
      {children}
    </section>
  );
}
/** Says plainly what a page cannot do yet. Never put a dead button there instead. */
export function NotYet({ children }: { children: ReactNode }) {
  return (
    <p className="not-yet">
      <span className="tag">尚未提供</span>
      <span>{children}</span>
    </p>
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

/** Versions from before the field refuse the whole library once a lock names a branch. */
export const BranchNote = () => (
  <p className="warn-text">
    分支名会记进库里。先把所有电脑上的 Continuo
    都升级：旧版读到它，会把整个库当成无效，停在原来的内容上。
  </p>
);
