import {
  Fold,
  LandingLabel,
  PathText,
  useAgents,
  useNames,
  useTitle,
  type CodeChange,
} from "../../common";

export const SHOWN = 6;

export function LandingName({ id }: { id: string }) {
  const landing = useAgents().layout?.targets.find((t) => t.id === id);
  const title = useTitle();
  return landing ? (
    <LandingLabel agent={landing.agent} landing={id} />
  ) : (
    <span className="muted">{title(id)}</span>
  );
}

/** Which files, who loads them and where. */
export function About({ change }: { change: CodeChange }) {
  const nameOf = useNames();
  const { connections, skills, targets, files } = change;
  const names = (slot: string, ids: string[]) =>
    ids.map((id) => nameOf(slot, id)).join("、");
  return (
    <>
      <div>
        <h3>变了 {files.total} 个文件</h3>
        <Paths paths={files.paths} total={files.total} />
      </div>
      <dl className="facts">
        {connections.length > 0 && (
          <div>
            <dt>会用到的连接</dt>
            <dd>{names("mcp", connections)}</dd>
          </div>
        )}
        {skills.length > 0 && (
          <div>
            <dt>会用到的技能</dt>
            <dd>{names("skill", skills)}</dd>
          </div>
        )}
        <div>
          <dt>在这 {targets.length} 份配置上</dt>
          <dd className="sync-item">
            {targets.map((id) => (
              <LandingName key={id} id={id} />
            ))}
          </dd>
        </div>
      </dl>
    </>
  );
}

function Paths({ paths, total }: { paths: string[]; total: number }) {
  const line = (path: string) => (
    <li key={path}>
      <PathText path={path} />
    </li>
  );
  const rest = paths.slice(SHOWN);
  return (
    <>
      <ul className="sync-paths">{paths.slice(0, SHOWN).map(line)}</ul>
      {total > SHOWN && (
        <Fold title={`还有 ${total - SHOWN} 个`}>
          <ul className="sync-paths">{rest.map(line)}</ul>
          {total > paths.length && (
            <p className="muted">
              太多了，这里只列前 {paths.length} 个。其余的在库文件夹里看。
            </p>
          )}
        </Fold>
      )}
    </>
  );
}
