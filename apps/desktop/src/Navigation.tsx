import { Icon, type IconName } from "./common/ui";
import type { PageId } from "./common/shell";

/** The whole main navigation (AGENTS.md): three pages, nothing else. */
export const PAGES: { id: PageId; title: string; icon: IconName }[] = [
  { id: "library", title: "知识库", icon: "library" },
  { id: "machine", title: "本机应用", icon: "device" },
  { id: "sync", title: "同步", icon: "sync" },
];

export function Navigation({
  page,
  onPage,
}: {
  page: PageId;
  onPage: (page: PageId) => void;
}) {
  return (
    <nav aria-label="主导航">
      {PAGES.map(({ id, title, icon }) => (
        <button
          key={id}
          type="button"
          aria-current={page === id ? "page" : undefined}
          onClick={() => onPage(id)}
        >
          <Icon name={icon} />
          {title}
        </button>
      ))}
    </nav>
  );
}
