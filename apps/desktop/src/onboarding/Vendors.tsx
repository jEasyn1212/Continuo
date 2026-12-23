import { useState } from "react";
import { agentName, BranchNote, PathText, Said } from "../common";
import { agentNames } from "./labels";
import type { Update } from "./progress";
import type { Item, VendorGrant, VendorView } from "./types";
import { pathProblem } from "./validate";

/** A skill that lies outside its agent's folder; what is there is not read yet. */
export const isExternal = (item: Item) =>
  item.column.column === "local" && !!item.external;

const save = (update: Update, id: string, grant: VendorGrant | null) =>
  update((old) => {
    const { [id]: _, ...rest } = old.vendors;
    return { vendors: grant ? { ...rest, [id]: grant } : rest };
  });

/** Several configurations of one agent often link to the same folder: it is named once. */
const once = (places: VendorGrant["sources"]) => [
  ...new Map(places.map((p) => [`${p.agent} ${p.path}`, p])).values(),
];

/** Skills linked from elsewhere: a folder is read only after the person asks for it. */
export function Vendors({
  items,
  views,
  grants,
  busy,
  update,
  reload,
}: {
  items: Item[];
  views: VendorView[];
  grants: Record<string, VendorGrant>;
  busy: boolean;
  update: Update;
  reload: () => void;
}) {
  const found = new Map<string, Item[]>();
  for (const item of items.filter(isExternal))
    found.set(item.id, [...(found.get(item.id) ?? []), item]);
  if (!found.size) return null;
  return (
    <section aria-label="从别处链接来的技能">
      <h3>
        从别处链接来的技能 <small>{found.size} 项</small>
      </h3>
      <p className="muted">
        这些技能放在 agent
        的目录之外，多半是第三方的。点「读取来源」才会去读那个文件夹，查出它来自哪个仓库；确认后，来源和当时的内容都会存进知识库。
      </p>
      <ul className="ob-items">
        {[...found].map(([id, links]) => (
          <Vendor
            // What was filled in starts over when the answer changes.
            key={`${id} ${JSON.stringify(grants[id] ?? null)}`}
            id={id}
            links={links}
            view={views.find((v) => v.id === id)}
            grant={grants[id]}
            busy={busy}
            save={(grant) => save(update, id, grant)}
            reload={reload}
          />
        ))}
      </ul>
    </section>
  );
}

function Vendor({
  id,
  links,
  view,
  grant,
  busy,
  save,
  reload,
}: {
  id: string;
  links: Item[];
  view?: VendorView;
  grant?: VendorGrant;
  busy: boolean;
  save: (grant: VendorGrant | null) => void;
  reload: () => void;
}) {
  const places = once(
    links.flatMap((item) =>
      item.sources.map(({ agent }) => ({ agent, path: item.external!.path })),
    ),
  );
  const [folder, setFolder] = useState("");
  const [repo, setRepo] = useState(grant?.repo ?? "");
  const [manifest, setManifest] = useState(
    grant
      ? (grant.manifest ?? "")
      : (links.find((l) => l.external?.manifest)?.external?.manifest ?? ""),
  );
  const [branch, setBranch] = useState(grant?.branch ?? "");
  const noCheckout = view?.missing.includes("checkout");
  const noRepo = view?.missing.includes("repo");
  const sources =
    noCheckout && folder.trim()
      ? once(places.map(({ agent }) => ({ agent, path: folder.trim() })))
      : (grant?.sources ?? places);
  const next: VendorGrant = {
    ...grant,
    sources,
    manifest: manifest.trim() || undefined,
    repo: repo.trim() || undefined,
    branch: branch.trim() || undefined,
  };
  const bad = [folder, manifest]
    .map((path) => path.trim() && pathProblem(path.trim()))
    .find(Boolean);
  return (
    <li>
      <strong>{id}</strong>
      <ul className="ob-sources" aria-label={`${id} 的位置`}>
        {places.map(({ agent, path }) => (
          <li key={`${agent} ${path}`}>
            <small>
              {agentName(agent)} 链到 <PathText path={path} />
            </small>
          </li>
        ))}
      </ul>
      {view?.problem && (
        <p className="warn-text">
          <Said text={view.problem} />
        </p>
      )}
      {view?.warnings.map((warning) => (
        <p key={warning} className="warn-text">
          <Said text={warning} />
        </p>
      ))}
      {noCheckout && (
        <label className="ob-field">
          <span className="warn-text">
            这个文件夹不在 git 检出里，查不出来源。
          </span>
          <input
            value={folder}
            spellCheck={false}
            aria-label={`${id} 的检出文件夹`}
            placeholder="~/src/skills/fold"
            onChange={(event) => setFolder(event.target.value)}
          />
          <small>
            先把上游仓库克隆到这台电脑，再填里面放着这个技能的文件夹。
          </small>
        </label>
      )}
      {(noRepo || view?.problem) && (
        <label className="ob-field">
          {noRepo && (
            <span className="warn-text">
              检出里没有写来源，或者写的地址不能用。
            </span>
          )}
          <input
            value={repo}
            spellCheck={false}
            aria-label={`${id} 的来源地址`}
            placeholder="https://github.com/owner/skills.git"
            onChange={(event) => setRepo(event.target.value)}
          />
          <small>上游仓库的地址，不要带用户名和令牌。</small>
        </label>
      )}
      <label className="ob-field">
        来源清单（可不填）
        <input
          value={manifest}
          spellCheck={false}
          aria-label={`${id} 的来源清单`}
          placeholder="skills.external.json 的完整路径"
          onChange={(event) => setManifest(event.target.value)}
        />
      </label>
      <label className="ob-field">
        以后跟哪个分支（可不填）
        <input
          value={branch}
          spellCheck={false}
          autoCapitalize="off"
          aria-label={`${id} 的分支`}
          placeholder="不填就跟来源的默认分支"
          onChange={(event) => setBranch(event.target.value)}
        />
      </label>
      {branch.trim() && <BranchNote />}
      {bad && <p className="warn-text">{bad}</p>}
      <div className="actions">
        {grant && (
          <button type="button" disabled={busy} onClick={() => save(null)}>
            先不导入
          </button>
        )}
        <button
          type="button"
          aria-label={`读取 ${id} 的来源`}
          disabled={
            busy ||
            !!bad ||
            (!!noCheckout && !folder.trim()) ||
            (!!noRepo && !repo.trim() && !manifest.trim())
          }
          onClick={() =>
            // Asked again as it was: the folder may have changed since.
            JSON.stringify(next) === JSON.stringify(grant)
              ? reload()
              : save(next)
          }
        >
          {grant ? "再读一次" : "读取来源"}
        </button>
      </div>
    </li>
  );
}

/** Where a third-party skill comes from, on the row that offers to store it. */
export function VendorSource({
  item,
  view,
  update,
}: {
  item: Item;
  view?: VendorView;
  update: Update;
}) {
  const pins = item.pins ?? [];
  if (!pins.length) return null;
  const [{ repo, commit, license, branch }] = pins;
  const listed = view?.listed_branch;
  const follow = (branch?: string) =>
    update((old) => ({
      vendors: {
        ...old.vendors,
        [item.id]: { ...old.vendors[item.id], branch },
      },
    }));
  const agents = agentNames([...new Set(item.sources.map((s) => s.agent))]);
  return (
    <>
      <p>
        第三方技能，{agents} 在用。来自 <code>{repo}</code>
        ，提交 <code>{commit.slice(0, 12)}</code>，许可
        {license === "UNKNOWN" ? "不明" : ` ${license}`}。
        {pins.length > 1 && `各 agent 的版本不同，一共存 ${pins.length} 份。`}
      </p>
      <p>
        以后看新版本，跟来源的{branch ? `「${branch}」分支` : "默认分支"}。
        {listed && listed !== branch && `来源清单里写的是「${listed}」分支。`}
      </p>
      {branch && <BranchNote />}
      <div className="actions">
        {listed && listed !== branch && (
          <button type="button" onClick={() => follow(listed)}>
            以后跟「{listed}」分支
          </button>
        )}
        {branch && (
          <button type="button" onClick={() => follow()}>
            以后跟默认分支
          </button>
        )}
        <button
          type="button"
          aria-label={`${item.id} 不用这个来源`}
          onClick={() => save(update, item.id, null)}
        >
          不用这个来源
        </button>
      </div>
    </>
  );
}
