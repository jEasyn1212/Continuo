import { useState } from "react";
import { PathText } from "./PathText";
import { Said } from "./plain";
import { oneLine } from "./visible";

/** The program of a connection that starts one, in `secret.list`: looked up, never run. */
export interface LocalProgram {
  command: string;
  args: string[];
  /** What to know before a secret is given to it, in words. */
  warnings: string[];
  /** Where a program of this name is on this machine. */
  candidates: string[];
  /** The one in use, or the only one there is. */
  selected: string | null;
  needs_choice: boolean;
  /** The connection names the path itself: there is nothing to choose. */
  fixed: boolean;
  /** Why nothing can be released to it. */
  error: string | null;
}
interface Place {
  target: string;
  program?: LocalProgram | null;
}

/** The programs the person chose. One command is one program for everything of a landing. */
export interface Programs {
  /** `undefined`: still to be chosen. */
  pathOf: (place: Place) => string | undefined;
  /** What is in the field, usable or not. */
  typed: (place: Place) => string;
  choose: (place: Place, path: string) => void;
  /** Whether its secrets can be released as it stands. */
  ready: (place: Place) => boolean;
  /** What the release takes for it: exactly the program on screen. */
  params: (place: Place) => { program_path?: string };
}

export function usePrograms(): Programs {
  const [chosen, setChosen] = useState<Record<string, string>>({});
  const key = ({ target, program }: Place) =>
    `${target}\0${program?.command ?? ""}`;
  const pathOf = (place: Place) => {
    const { program } = place;
    if (!program) return undefined;
    const { candidates, selected, fixed } = program;
    if (fixed) return selected ?? undefined;
    const own = chosen[key(place)]?.trim();
    if (own && candidates.includes(own)) return own;
    if (selected) return selected;
    return !candidates.length && own?.startsWith("/") ? own : undefined;
  };
  return {
    pathOf,
    typed: (place) => chosen[key(place)] ?? "",
    choose: (place, path) =>
      setChosen((old) => ({ ...old, [key(place)]: path })),
    ready: (place) =>
      !place.program || (!place.program.error && !!pathOf(place)),
    params: (place) => {
      const path = pathOf(place);
      return path && !place.program!.fixed ? { program_path: path } : {};
    },
  };
}

/** Which program gets the secret, and with what: said in full before it is released. */
export function ReleaseProgram({
  of: place,
  name,
  programs,
  busy,
}: {
  of: Place;
  /** The connection, to tell one field from another. */
  name: string;
  programs: Programs;
  busy: boolean;
}) {
  const { program } = place;
  if (!program) return null;
  const { args, candidates, error, fixed, selected } = program;
  const command = oneLine(program.command);
  const path = programs.pathOf(place);
  const typed = programs.typed(place);
  const choice = !error && !fixed && candidates.length > (selected ? 1 : 0);
  const field = !error && !fixed && !selected && !candidates.length;
  return (
    <div className="release-program">
      {choice ? (
        <label>
          交给哪个 {command}
          <select
            aria-label={`${name} 的密钥交给哪个 ${command}`}
            value={path ?? ""}
            disabled={busy}
            onChange={(event) => programs.choose(place, event.target.value)}
          >
            {!path && <option value="">这台电脑上有几个，选一个</option>}
            {candidates.map((candidate) => (
              <option key={candidate} value={candidate}>
                {oneLine(candidate)}
              </option>
            ))}
          </select>
        </label>
      ) : field ? (
        <label>
          这台电脑上没有找到 {command}，填它的完整路径
          <input
            aria-label={`${name} 要用的 ${command} 的完整路径`}
            placeholder={`以 / 开头，比如 /opt/tools/bin/${command}`}
            value={typed}
            disabled={busy}
            spellCheck={false}
            autoComplete="off"
            onChange={(event) => programs.choose(place, event.target.value)}
          />
          {typed.trim() && !path && (
            <small className="warn-text">要写完整路径，以 / 开头。</small>
          )}
        </label>
      ) : (
        <small>
          交给程序：{path ? <PathText path={path} /> : <code>{command}</code>}
        </small>
      )}
      {args.length > 0 && (
        <small className="release-args">
          带的参数：
          {args.map((arg, index) => (
            <code key={index}>{oneLine(arg)}</code>
          ))}
        </small>
      )}
      {program.warnings.map((warning, index) => (
        <small key={index} className="warn-text">
          <Said text={warning} />
        </small>
      ))}
      {error && (
        <small className="warn-text">
          现在不能放行：
          <Said text={error} />
        </small>
      )}
    </div>
  );
}
