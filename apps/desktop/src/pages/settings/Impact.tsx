import { effectName, type Effect, Said, useNames } from "../../common";
import { Fold, PathText } from "../../design";
import { useConfigName, useMachine } from "../../data";

type File = { path: string; targets: string[] };

/** 清单有时列技能目录，影响列的是里面的脚本，删除目录时则相反。 */
function owners(files: File[], path?: string) {
  if (!path) return [];
  const exact = files.filter((f) => f.path === path);
  const related = exact.length
    ? exact
    : files.filter(
        (f) => path.startsWith(f.path + "/") || f.path.startsWith(path + "/"),
      );
  return [...new Set(related.flatMap((f) => f.targets))].sort();
}

export function Impact({
  effects,
  resources,
}: {
  effects: Effect[];
  resources?: File[];
}) {
  const title = useConfigName();
  const name = useNames();
  const { data } = useMachine();
  const files =
    resources ??
    data?.targets?.flatMap((t) =>
      t.regions.map((r) => ({
        path: r.region.path,
        targets: [t.target, ...(r.other_targets ?? [])],
      })),
    ) ??
    [];
  const groups = new Map<string, Map<string, Effect[]>>();
  for (const effect of effects) {
    const ids = owners(files, effect.path);
    const key =
      ids.map(title).join("、") || (effect.path ? "其他文件" : "整批交接");
    const group = groups.get(key) ?? new Map<string, Effect[]>();
    const changes = group.get(effect.kind) ?? [];
    changes.push(effect);
    group.set(effect.kind, changes);
    groups.set(key, group);
  }
  if (!effects.length)
    return <p className="muted">只改文字，没有需要特别留意的影响。</p>;
  return (
    <div className="block" aria-label="需要留意的影响">
      {[...groups].map(([label, group]) => (
        <div key={label} className="tight">
          <h3>{label}</h3>
          {[...group].map(([kind, rows]) => (
            <Fold key={kind} title={`${effectName(kind)} · ${rows.length} 处`}>
              {rows.map(({ path, entry, detail }, index) => (
                <div key={index}>
                  <p>
                    {entry && <strong>{name(null, entry)} </strong>}
                    <Said text={detail} />
                  </p>
                  {path && <PathText path={path} />}
                </div>
              ))}
            </Fold>
          ))}
        </div>
      ))}
    </div>
  );
}
