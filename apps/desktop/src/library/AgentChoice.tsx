import { agentName } from "../common";

/** Every agent, or only the ticked ones. What was ticked stays while it does not count. */
export function AgentChoice({
  legend,
  agents,
  all,
  picked,
  disabled,
  none,
  onAll,
  onPicked,
}: {
  legend: string;
  agents: string[];
  all: boolean;
  picked: string[];
  disabled: boolean;
  /** Said while nobody is ticked. */
  none: string;
  onAll: (all: boolean) => void;
  onPicked: (picked: string[]) => void;
}) {
  return (
    <fieldset className="library-scope" disabled={disabled}>
      <legend>{legend}</legend>
      <label>
        <input type="radio" checked={all} onChange={() => onAll(true)} />
        <span>
          <strong>所有 agent</strong>
          <small>以后新接上的也会有</small>
        </span>
      </label>
      <label>
        <input type="radio" checked={!all} onChange={() => onAll(false)} />
        <span>
          <strong>只给选中的 agent</strong>
          <small>以后新接上的不会自动有，要回到这里加</small>
        </span>
      </label>
      {!all && (
        <div className="library-agents">
          {agents.map((agent) => (
            <label key={agent}>
              <input
                type="checkbox"
                checked={picked.includes(agent)}
                onChange={(e) =>
                  onPicked(
                    e.target.checked
                      ? [...picked, agent]
                      : picked.filter((other) => other !== agent),
                  )
                }
              />
              <span>{agentName(agent)}</span>
            </label>
          ))}
        </div>
      )}
      {!all && !agents.some((agent) => picked.includes(agent)) && (
        <p className="warn-text">{none}</p>
      )}
    </fieldset>
  );
}
