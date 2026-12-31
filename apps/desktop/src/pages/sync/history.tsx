/** What is wrong in the history of the private repository: what, since when, and what to do. */
import {
  Fold,
  PathText,
  Said,
  type ServiceError,
  type Version,
} from "../../common";
import { ruleText, time, useEntryName } from "../../common/sync/model";

interface Slip extends Version {
  /** A file, or the entry that went; absent where its name is not to be told. */
  path?: string | null;
  kind: string;
  why: string;
}
interface Refused extends Version {
  path?: string | null;
  rule: string;
}

function Name({ path }: { path?: string | null }) {
  const nameOf = useEntryName();
  if (!path) return <strong>一个名字不便显示的文件</strong>;
  const live = path.replace(/^deleted\//, "");
  const [layer, name] = live.split("/");
  const entry = name && `${layer}/${name.replace(/\.(md|toml)$/, "")}`;
  const shown = nameOf(entry || path);
  return (
    <>
      {shown.layer && <span className="muted">{shown.layer} </span>}
      <strong>{shown.name}</strong>
      {live !== path && "的删除标记"}
    </>
  );
}

const how = ({ at, outside }: Version) =>
  `${time(at)}，${outside ? "没有经过 Continuo，是在网页上或者直接用 Git 改的" : "是用 Continuo 存的，记录里没有写是哪台电脑"}`;

function Rows({ slips }: { slips: Slip[] }) {
  return (
    <>
      <ul className="sync-findings">
        {slips.map((slip) => (
          <li key={slip.commit + slip.kind + slip.path}>
            <p>
              <Name path={slip.path} />：<Said text={slip.why} />。
            </p>
            <p className="muted">{how(slip)}。</p>
          </li>
        ))}
      </ul>
      <Fold title="详细">
        <ul className="bullets">
          {slips.map(({ path, commit, kind }) => (
            <li key={commit + kind + path}>
              {path && <PathText path={path} />} 提交 <code>{commit}</code>
            </li>
          ))}
        </ul>
      </Fold>
    </>
  );
}

/** Mistakes that can be passed over, or could be once the newest version is right. */
export function Slips({ error }: { error: ServiceError }) {
  const slips = error.details.slips as Slip[];
  if (!error.details.now)
    return (
      <div className="notice error" role="alert">
        <strong>私有仓库的历史里有写坏过的内容，最新的一版已经改好了</strong>
        <p>
          每次提交都要检查，所以同步先停在这里。看过下面这些，点「跳过这几处」，就能接着同步。
        </p>
        <Rows slips={slips} />
      </div>
    );
  const removed = slips.every((slip) => slip.kind === "removed");
  return (
    <div className="notice error" role="alert">
      <strong>私有仓库里最新的一版有写错的地方，同步先停下</strong>
      <Rows slips={slips} />
      <p>
        {removed
          ? "到仓库网页上把那一次删除退回去，再同步。真要删，再到「提示词」「技能」或「MCP 连接」里删。"
          : "到仓库网页上把它改对，或者退回那一次改动，再同步。"}
        改好以前不收取也不推送，这台电脑上的内容没有变，照常能用。
      </p>
    </div>
  );
}

/** What is never passed over. The service words it whole; the commits are for who looks. */
export function NotSkipped({ error }: { error: ServiceError }) {
  const refused = error.details.refused as Refused[];
  const back = error.details.back as Version | null | undefined;
  return (
    <div className="notice error" role="alert">
      <strong>
        {error.details.reason === "note_unsealed"
          ? "有一篇整份加密的笔记被换成了明文，没有合进来"
          : "私有仓库的历史里有不能放过的内容，同步先停下"}
      </strong>
      <p>
        <Said text={error.message} />。
      </p>
      <p>这台电脑上的内容没有变，照常能用。</p>
      <Fold title="详细">
        <ul className="bullets">
          {refused.map(({ path, rule, commit, at }, index) => (
            <li key={index}>
              {path && <PathText path={path} />} {ruleText(rule)[0]}：{time(at)}
              ，提交 <code>{commit}</code>
            </li>
          ))}
          {back && (
            <li>
              可以退回到：{time(back.at)}，提交 <code>{back.commit}</code>
            </li>
          )}
        </ul>
      </Fold>
    </div>
  );
}
