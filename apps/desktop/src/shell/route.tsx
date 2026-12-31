/*
 * 页面地址：`#/prompts/speaking`。能前进、后退，也能直接打开。离开没保存的内容时先问，
 * 问的还是 `DraftGuard` 那一个弹窗。
 */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useLeave } from "../common/drafts";
import type { PageId as MainPage } from "../common/shell";

/** 侧栏的 7 个，加上「开始」：第一次打开、收进来、从仓库恢复。 */
export type PageId = MainPage | "start";
const PAGES: readonly string[] = [
  "todo",
  "prompts",
  "skills",
  "connections",
  "agents",
  "sync",
  "settings",
  "start",
] satisfies PageId[];
const HOME: PageId = "todo";

export interface Place {
  page: PageId;
  /** 页名后面的每一段，已经解码。 */
  path: string[];
}
/** 一个地址。页面里换页一律写 `<a href={to("prompts", id)}>`，点了由外壳接管。 */
export const to = (page: PageId, ...path: string[]) =>
  `#/${[page, ...path.map(encodeURIComponent)].join("/")}`;

export function parse(hash: string): Place {
  const [page, ...path] = hash
    .replace(/^#\/?/, "")
    .split("/")
    .filter((part) => part)
    .map((part) => {
      try {
        return decodeURIComponent(part);
      } catch {
        return part;
      }
    });
  return PAGES.includes(page)
    ? { page: page as PageId, path }
    : { page: HOME, path: [] };
}

interface Options {
  /** 顶掉当前这一条，后退时不再经过它。改名以后、第一次打开时用。 */
  replace?: boolean;
  /** 已经问过了：不再问没保存的内容。 */
  asked?: boolean;
  /** 还在这个地址上才去。 */
  from?: string;
}
type Go = (address: string, options?: Options) => Promise<boolean>;
const RouteContext = createContext<{
  place: Place;
  address: string;
  go: Go;
} | null>(null);
function useRouter() {
  const route = useContext(RouteContext);
  if (!route) throw new Error("Router is missing");
  return route;
}
export const useRoute = () => useRouter().place;
/** 用代码换页（存好以后、按了快捷键）。回答去了没有：有没保存的内容又选了继续编辑，就没去。 */
export const useGo = () => useRouter().go;
/**
 * 做完一件要等的事（存好、改名、删掉）以后换页。等的时候人已经去了别处，就不把他拽回来：
 * 以画这一页时的地址为准，所以要在做事的那个组件或者它的上层里取。
 */
export function useGoAfter() {
  const { address: from, go } = useRouter();
  return (address: string, options?: Pick<Options, "replace">) =>
    go(address, { ...options, asked: true, from });
}

/** 前面还有没有自己的页：没有时别退出去。 */
export const canGoBack = () => (numberOf(history.state) ?? 0) > 0;
/** 历史里的每一条带着自己的序号，才知道这次是前进还是后退、留下来时要走回几步。 */
const numberOf = (state: unknown): number | undefined =>
  typeof (state as { n?: unknown } | null)?.n === "number"
    ? (state as { n: number }).n
    : undefined;

export function Router({ children }: { children: ReactNode }) {
  const leave = useLeave();
  const [{ place, address }, setAt] = useState(() => ({
    place: parse(location.hash),
    address: location.hash,
  }));
  const at = useRef({ n: 0, address: location.hash });
  /** 正在问要不要离开；这期间浏览器再动，问完一起对账。 */
  const asking = useRef(false);
  /** 自己走回去引起的那几次，不用再问。 */
  const own = useRef(0);

  const show = useCallback((n: number) => {
    const address = location.hash;
    at.current = { n, address };
    setAt({ place: parse(address), address });
  }, []);
  const go = useCallback<Go>(
    async (address, { replace, asked, from } = {}) => {
      if (from !== undefined && from !== at.current.address) return false;
      if (address === at.current.address) {
        // 还是这一页，也当成重新打开一次。
        setAt({ place: parse(address), address });
        return true;
      }
      if (asking.current) return false;
      if (!asked) {
        asking.current = true;
        const free = await leave();
        asking.current = false;
        if (!free) return false;
      }
      const n = at.current.n + (replace ? 0 : 1);
      history[replace ? "replaceState" : "pushState"]({ n }, "", address);
      show(n);
      return true;
    },
    [leave, show],
  );

  useEffect(() => {
    const n = numberOf(history.state) ?? 0;
    history.replaceState({ ...history.state, n }, "");
    at.current = { n, address: location.hash };
    async function moved() {
      if (own.current) {
        own.current--;
        return;
      }
      if (asking.current || location.hash === at.current.address) return;
      asking.current = true;
      const free = await leave();
      asking.current = false;
      const here = numberOf(history.state);
      if (free) {
        // 手输的地址没有序号，算新开的一条。
        const n = here ?? at.current.n + 1;
        if (here === undefined) history.replaceState({ n }, "");
        show(n);
        return;
      }
      const back = here === undefined ? -1 : at.current.n - here;
      if (!back) return;
      own.current++;
      history.go(back);
    }
    function clicked(event: MouseEvent) {
      if (event.defaultPrevented || event.button) return;
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey)
        return;
      const link = (event.target as Element).closest?.('a[href^="#/"]');
      if (!link) return;
      event.preventDefault();
      void go(link.getAttribute("href")!);
    }
    window.addEventListener("popstate", moved);
    document.addEventListener("click", clicked);
    return () => {
      window.removeEventListener("popstate", moved);
      document.removeEventListener("click", clicked);
    };
  }, [go, leave, show]);

  const value = useMemo(() => ({ place, address, go }), [place, address, go]);
  return (
    <RouteContext.Provider value={value}>{children}</RouteContext.Provider>
  );
}
