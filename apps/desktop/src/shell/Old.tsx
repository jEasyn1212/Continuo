/*
 * 旧界面：三页原样放着，新页面都做好以后连同 `old-pages.ts` 和旧的 css 一起删掉。
 * 它的样式只作用在 `.old` 里面，和新页面互不影响。
 */
import { useEffect, useMemo, useRef } from "react";
import type { PageId, Part } from "../common/shell";
import { Segmented } from "../design";
import { LibraryPage } from "../library";
import { MachinePage } from "../machine";
import { PAGES } from "../Navigation";
import { SyncPage } from "../sync";
import { to, useGo, useRoute, type Place } from "./route";

const CONTENT = { library: LibraryPage, machine: MachinePage, sync: SyncPage };
const PARTS: readonly string[] = [
  "overview",
  "waiting",
  "records",
  "disclosure",
] satisfies Part[];

export const oldPageOf = (place: Place): PageId =>
  PAGES.find((p) => p.id === place.path[0])?.id ?? "library";
/** 旧的同步页打开时要停在哪一块。每次打开都是新的一个，它靠这个认出来。 */
export function useOldPart(place: Place) {
  return useMemo(() => {
    const [, part, item] = place.path;
    return place.page === "old" && PARTS.includes(part)
      ? { id: part as Part, item }
      : undefined;
  }, [place]);
}

export function OldPages() {
  const place = useRoute();
  const go = useGo();
  const page = oldPageOf(place);
  const part = useOldPart(place);
  const main = useRef<HTMLElement>(null);
  useEffect(() => {
    main.current?.scrollTo?.(0, 0);
    const at = part && `[data-part="${part.id}"]`;
    const target =
      (at && main.current?.querySelector<HTMLElement>(at)) ||
      main.current?.querySelector<HTMLElement>("h1");
    target?.focus();
  }, [page, part]);
  const Content = CONTENT[page];
  return (
    <>
      <div className="ui">
        <div className="strip">
          <span className="grow">
            旧界面。新页面做好一页，就少一页要来这里。
          </span>
          <Segmented
            label="旧界面的三页"
            value={page}
            options={PAGES.map(({ id, title }) => ({ id, text: title }))}
            onChange={(next) => void go(to("old", next))}
          />
        </div>
      </div>
      <div className="old app-page">
        <main ref={main}>
          <Content />
        </main>
      </div>
    </>
  );
}
