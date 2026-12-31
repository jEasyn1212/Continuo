import { useCallback, useEffect, useLayoutEffect, useState } from "react";
import { PathText } from "./PathText";
import type { TakeoverPreview } from "./TakeoverPlan";
import { oneLine } from "./visible";

/** A link an older tool left where the library installs something of the same name. */
interface OldLink {
  path: string;
  /** What is written in the link, relative or not. */
  to?: string;
  /** Not allowed to be read, or read and not the same as the library's. */
  behind?: "unread" | "different";
}
interface Choice {
  links: OldLink[];
  chosen: string[];
}

const asked = (plan: TakeoverPreview, before: OldLink[]): OldLink[] =>
  [
    ...plan.blockers.flatMap(({ kind, path, link, behind }) =>
      kind === "unverified_link" && path ? [{ path, to: link, behind }] : [],
    ),
    // Once chosen, a link is no blocker any more; why it had been one is known from before.
    ...(plan.replaced_links ?? []).map(({ path, original_target: to }) => ({
      path,
      to,
      behind: before.find((l) => l.path === path && l.to === to)?.behind,
    })),
  ].sort((a, b) => (a.path < b.path ? -1 : 1));

/**
 * Which old links a takeover moves away. A changed choice is a new preview, asked for once the
 * person stops ticking; `params` go with the preview and, the same, with the takeover.
 */
export function useLinkChoice() {
  const [{ links, chosen }, setChoice] = useState<Choice>({
    links: [],
    chosen: [],
  });
  const [sent, setSent] = useState(chosen);
  const settled = sent === chosen;
  useEffect(() => {
    if (settled) return;
    const timer = setTimeout(() => setSent(chosen), 400);
    return () => clearTimeout(timer);
  }, [chosen, settled]);
  const choose = useCallback(
    (paths: string[]) => setChoice((old) => ({ ...old, chosen: paths })),
    [],
  );
  const note = useCallback(
    (plan: TakeoverPreview) =>
      setChoice((old) => {
        const now = asked(plan, old.links);
        // Chosen for where it led: a link that leads elsewhere by now is asked about again.
        const same = old.chosen.filter((path) => {
          const known = old.links.find((l) => l.path === path);
          return now.some((l) => l.path === path && l.to === known?.to);
        });
        return {
          links: now,
          chosen: same.length === old.chosen.length ? old.chosen : same,
        };
      }),
    [],
  );
  return {
    links,
    chosen,
    choose,
    note,
    settled,
    params: sent.length ? { replace_links: [...sent].sort() } : {},
  };
}

/** Where a link is and what it is called; a text that is only its `SKILL.md` has its folder's name. */
function placed(path: string): [folder: string, name: string] {
  const parts = path.split("/");
  const at = parts.at(-1) === "SKILL.md" ? -2 : -1;
  return [parts.slice(0, at).join("/"), parts.slice(at).join("/")];
}

/**
 * The old links that wait for the person, folder by folder. They stay on the screen while the
 * preview is read again, `plan` being the current one if there is any.
 */
export function OldLinks({
  choice,
  plan,
  busy,
  again,
}: {
  choice: ReturnType<typeof useLinkChoice>;
  plan: TakeoverPreview | undefined;
  busy: boolean;
  again: () => void;
}) {
  const { links, chosen, choose, note } = choice;
  useLayoutEffect(() => {
    if (plan) note(plan);
  }, [plan, note]);
  if (!links.length) return null;
  const folders = new Map<string, (OldLink & { name: string })[]>();
  for (const link of links) {
    const [folder, name] = placed(link.path);
    folders.set(folder, [...(folders.get(folder) ?? []), { ...link, name }]);
  }
  const left = links.length - chosen.length;
  return (
    <section className="notice old-links" aria-label="旧链接">
      <strong>有 {links.length} 个旧链接要你决定</strong>
      <p>
        它们和库里的技能或文字同名，但不能确定指向的是同一份内容。勾上的会移走，用库里的；全部决定了才能继续。
      </p>
      <p className="muted">
        只移走链接本身，它指向的文件夹和文件不动，全部还原到交接之前时会恢复。想留着哪个，先给它改个名字，再点「重新核对」。
      </p>
      <div className="old-links-bar">
        <span role="status">
          已选 {chosen.length} 个{left > 0 && `，还有 ${left} 个没决定`}
        </span>
        <button
          type="button"
          disabled={busy || !left}
          onClick={() => choose(links.map((l) => l.path))}
        >
          全选
        </button>
        <button
          type="button"
          disabled={busy || !chosen.length}
          onClick={() => choose([])}
        >
          全不选
        </button>
        <button type="button" disabled={busy} onClick={again}>
          重新核对
        </button>
      </div>
      <div className="old-links-list">
        {[...folders].map(([folder, inside]) => (
          <fieldset key={folder} disabled={busy}>
            <legend>
              <PathText path={folder} /> 里的 {inside.length} 个
            </legend>
            <ul>
              {inside.map(({ path, name, to, behind }) => (
                <li key={path}>
                  <label>
                    <input
                      type="checkbox"
                      checked={chosen.includes(path)}
                      onChange={(event) =>
                        choose(
                          event.target.checked
                            ? [...chosen, path]
                            : chosen.filter((p) => p !== path),
                        )
                      }
                    />
                    <span>{oneLine(name)}</span>
                  </label>
                  <small>
                    {to !== undefined && (
                      <>
                        指向 <PathText path={to} />
                      </>
                    )}
                    {behind && (
                      <span
                        className={behind === "different" ? "tag warn" : "tag"}
                      >
                        {behind === "different" ? "内容不同" : "没核对过"}
                      </span>
                    )}
                  </small>
                </li>
              ))}
            </ul>
          </fieldset>
        ))}
      </div>
    </section>
  );
}
