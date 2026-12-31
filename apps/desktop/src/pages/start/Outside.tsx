import { useState } from "react";
import { agentName, BranchNote, PathText, Said } from "../../common";
import { Button, Field, Fold } from "../../design";
import type { Update } from "../../onboarding/progress";
import type { Item, VendorGrant, VendorView } from "../../onboarding/types";
import { pathProblem } from "../../onboarding/validate";
import { firstGrant, once, outsideOf, vendorsPlaces } from "./links";

const save = (update: Update, id: string, grant: VendorGrant | null) =>
  update((old) => {
    const { [id]: _, ...rest } = old.vendors;
    return { vendors: grant ? { ...rest, [id]: grant } : rest };
  });

/** 用链接接进来的技能。人点了才去读那个文件夹，查出它来自哪个仓库，然后才能勾。 */
export function Outside({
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
  const found = outsideOf(items);
  const unread = [...found].filter(([id]) => !grants[id]);
  if (!found.size) return null;
  return (
    <section className="block outside" aria-label="从别处链接来的技能">
      <div className="line apart">
        <p className="grow">
          <strong>{found.size} 个是从别处链接来的，还没读。</strong>
          <span className="sub">
            {" "}
            多半是别人写的。点了才去读那个文件夹，查出来自哪个仓库；收的话，来源和现在的内容都会存进库里。
          </span>
        </p>
        {unread.length > 1 && (
          <Button
            disabled={busy}
            onClick={() =>
              update((old) => ({
                vendors: {
                  ...old.vendors,
                  ...Object.fromEntries(
                    unread.map(([id, links]) => [id, firstGrant(links)]),
                  ),
                },
              }))
            }
          >
            读这 {unread.length} 个的来源
          </Button>
        )}
      </div>
      <ul className="rows">
        {[...found].map(([id, links]) => (
          <One
            // 回答变了，填过的从头来。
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

function One({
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
  const places = vendorsPlaces(links);
  const [folder, setFolder] = useState("");
  const [repo, setRepo] = useState(grant?.repo ?? "");
  const [manifest, setManifest] = useState(
    grant ? (grant.manifest ?? "") : (firstGrant(links).manifest ?? ""),
  );
  const [branch, setBranch] = useState(grant?.branch ?? "");
  const noCheckout = view?.missing.includes("checkout");
  const noRepo = view?.missing.includes("repo");
  const next: VendorGrant = {
    ...grant,
    sources:
      noCheckout && folder.trim()
        ? once(places.map(({ agent }) => ({ agent, path: folder.trim() })))
        : (grant?.sources ?? places),
    manifest: manifest.trim() || undefined,
    repo: repo.trim() || undefined,
    branch: branch.trim() || undefined,
  };
  const wrong = (path: string) =>
    path.trim() ? pathProblem(path.trim()) : null;
  const input = (
    label: string,
    value: string,
    onChange: (value: string) => void,
    placeholder: string,
  ) => (
    <input
      className="in mono"
      aria-label={`${id} 的${label}`}
      value={value}
      placeholder={placeholder}
      spellCheck={false}
      autoCapitalize="off"
      onChange={(event) => onChange(event.target.value)}
    />
  );
  return (
    <li className="block">
      <div className="line apart">
        <span className="grow">
          <span className="firm">{id}</span>
          {places.map(({ agent, path }) => (
            <span key={`${agent} ${path}`} className="sub small">
              {" "}
              {agentName(agent)} 链到 <PathText path={path} />
            </span>
          ))}
        </span>
        {grant && (
          <Button
            kind="txt"
            disabled={busy}
            aria-label={`先不收 ${id}`}
            onClick={() => save(null)}
          >
            先不收
          </Button>
        )}
        <Button
          aria-label={`读 ${id} 的来源`}
          disabled={
            busy ||
            !!wrong(folder) ||
            !!wrong(manifest) ||
            (!!noCheckout && !folder.trim()) ||
            (!!noRepo && !repo.trim() && !manifest.trim())
          }
          onClick={() =>
            // 问的还是原来那样：文件夹里的东西可能已经变了。
            JSON.stringify(next) === JSON.stringify(grant)
              ? reload()
              : save(next)
          }
        >
          {grant ? "再读一次" : "读来源"}
        </Button>
      </div>
      {[
        ...(view?.problem ? [view.problem] : []),
        ...(view?.warnings ?? []),
      ].map((text) => (
        <p key={text} className="mark">
          <Said text={text} />
        </p>
      ))}
      {noCheckout && (
        <Field
          label="检出的文件夹"
          note="先把上游仓库克隆到这台电脑，再填里面放着这个技能的文件夹"
          wrong={wrong(folder)}
        >
          <p className="mark">这个文件夹不在 git 检出里，查不出来源。</p>
          {input("检出文件夹", folder, setFolder, "~/src/skills/fold")}
        </Field>
      )}
      {(noRepo || view?.problem) && (
        <Field label="来源地址" note="上游仓库的地址，不要带用户名和令牌">
          {noRepo && (
            <p className="mark">检出里没有写来源，或者写的地址不能用。</p>
          )}
          {input(
            "来源地址",
            repo,
            setRepo,
            "https://github.com/owner/skills.git",
          )}
        </Field>
      )}
      <Fold title="来源清单和分支，可以不填" open={!!grant && !!view?.problem}>
        <div className="form">
          <Field label="来源清单" wrong={wrong(manifest)}>
            {input(
              "来源清单",
              manifest,
              setManifest,
              "skills.external.json 的完整路径",
            )}
          </Field>
          <Field label="以后跟哪个分支">
            {input("分支", branch, setBranch, "不填就跟来源的默认分支")}
          </Field>
          {branch.trim() && <BranchNote />}
        </div>
      </Fold>
    </li>
  );
}

/** 读过来源的那一行：从哪来、哪一版、什么许可、以后跟哪个分支。 */
export function Origin({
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
  return (
    <div className="tight">
      <p className="wrap">
        来自 <code>{repo}</code>，版本 <code>{commit.slice(0, 12)}</code>，许可
        {license === "UNKNOWN" ? "不明" : ` ${license}`}。
        {pins.length > 1 && `各 agent 的版本不同，一共存 ${pins.length} 份。`}
      </p>
      <p>
        以后看新版本，跟来源的{branch ? `「${branch}」分支` : "默认分支"}。
        {listed && listed !== branch && `来源清单里写的是「${listed}」分支。`}
      </p>
      {branch && <BranchNote />}
      <div className="line">
        {listed && listed !== branch && (
          <Button onClick={() => follow(listed)}>以后跟「{listed}」分支</Button>
        )}
        {branch && <Button onClick={() => follow()}>以后跟默认分支</Button>}
        <Button
          kind="txt"
          aria-label={`${item.id} 不用这个来源`}
          onClick={() => save(update, item.id, null)}
        >
          不用这个来源
        </Button>
      </div>
    </div>
  );
}
