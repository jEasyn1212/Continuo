import { useState } from "react";
import { useNames } from "./agents";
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
  /** What is wrong; another program only helps where it is the program. */
  error_in?: "program" | "arguments" | null;
}
interface Place {
  target: string;
  program?: LocalProgram | null;
}

/** What the person is choosing: one of those found, or a path of their own as it is typed. */
interface Edit {
  path: string;
  own: boolean;
}
/** A connection, as far as it says which program it starts (`secret.list`). */
interface Starts extends Place {
  entry?: string;
  with?: string[];
}

/** The programs the person chose. One command is one program for everything of a landing. */
export interface Programs {
  /** `undefined`: still to be chosen. */
  pathOf: (place: Place) => string | undefined;
  /** Set while it is being chosen or changed. */
  edit: (place: Place) => Edit | undefined;
  /** `null`: back to the one there was. */
  choose: (place: Starts, edit: Edit | null) => void;
  /** Whether its secrets can be released as it stands. */
  ready: (place: Place) => boolean;
  /** Its `error` is all there is to say: no other program is being chosen for it. */
  barred: (place: Place) => boolean;
  /** Whether another one is chosen than the one in use. */
  changed: (place: Place) => boolean;
  /** Other connections that get the same program with it. */
  along: (place: Starts) => string[];
  /** What the release takes for it: exactly the program on screen. */
  params: (place: Place) => { program_path?: string };
}

/** Another program may be chosen: nothing is wrong, or only this one is. */
const open = ({ fixed, error, error_in }: LocalProgram) =>
  !fixed && (!error || error_in === "program");
const optionsOf = ({ selected, candidates }: LocalProgram) => [
  ...new Set([...(selected ? [selected] : []), ...candidates]),
];

export function usePrograms(uses: Starts[] = []): Programs {
  const [edits, setEdits] = useState<Record<string, Edit>>({});
  const keyOf = (target: string, program: LocalProgram) =>
    `${target}\0${program.command}`;
  const edit = ({ target, program }: Place) =>
    program ? edits[keyOf(target, program)] : undefined;
  /** The landings that have the connection from the same file: the choice is for all of them. */
  const having = ({ target, entry, with: others = [] }: Starts) => [
    target,
    ...others.filter((other) =>
      uses.some((use) => use.target === other && use.entry === entry),
    ),
  ];
  const pathOf = (place: Place) => {
    const { program } = place;
    const now = edit(place);
    if (!program) return undefined;
    if (!now || !open(program)) return program.selected ?? undefined;
    const path = now.path.trim();
    const known = now.own
      ? path.startsWith("/")
      : optionsOf(program).includes(path);
    return known ? path : undefined;
  };
  const changed = (place: Place) => {
    const path = pathOf(place);
    return !!edit(place) && !!path && path !== place.program?.selected;
  };
  return {
    pathOf,
    edit,
    changed,
    barred: (place) =>
      !!place.program?.error && !(open(place.program) && edit(place)),
    choose: (place, to) => {
      const { program } = place;
      if (!program) return;
      const keys = having(place).map((target) => keyOf(target, program));
      setEdits((old) =>
        Object.fromEntries([
          ...Object.entries(old).filter(([key]) => !keys.includes(key)),
          ...(to ? keys.map((key) => [key, to] as const) : []),
        ]),
      );
    },
    ready: (place) =>
      !place.program ||
      (place.program.error ? changed(place) : !!pathOf(place)),
    along: (place) => {
      const targets = having(place);
      return [
        ...new Set(
          uses.flatMap(({ target, entry, program }) =>
            entry &&
            entry !== place.entry &&
            targets.includes(target) &&
            !program?.fixed &&
            program?.command === place.program?.command
              ? [entry]
              : [],
          ),
        ),
      ];
    },
    params: (place) => {
      const path = pathOf(place);
      return path && !place.program!.fixed ? { program_path: path } : {};
    },
  };
}

const OWN = "own";
/** Which program gets the secret, and with what: said in full before it is released. */
export function ReleaseProgram({
  of: place,
  name,
  programs,
  busy,
  released,
}: {
  of: Starts;
  /** The connection, to tell one field from another. */
  name: string;
  programs: Programs;
  busy: boolean;
  /** It is released already: only which program it is, until that is changed. */
  released?: boolean;
}) {
  const nameOf = useNames();
  const { program } = place;
  if (!program) return null;
  const { args, error, selected } = program;
  const free = open(program);
  const command = oneLine(program.command);
  const options = optionsOf(program);
  const edit = programs.edit(place);
  const path = programs.pathOf(place);
  const choosing = free && (!!edit || !selected);
  const others = programs.along(place).map((entry) => nameOf("mcp", entry));
  // With nothing else to choose from there is only a path to fill in.
  const choice = options.length > (selected ? 1 : 0);
  const own = !choice || !!edit?.own;
  return (
    <div className="release-program">
      {!choosing && (
        <div className="release-which">
          <small>
            交给：{path ? <PathText path={path} /> : <code>{command}</code>}
          </small>
          {free && (
            <button
              type="button"
              aria-label={`${name} 换成别的程序`}
              disabled={busy}
              onClick={() =>
                programs.choose(
                  place,
                  choice
                    ? { path: selected!, own: false }
                    : { path: "", own: true },
                )
              }
            >
              换成别的程序
            </button>
          )}
        </div>
      )}
      {choosing && choice && (
        <label>
          交给哪个 {command}
          <select
            aria-label={`${name} 的密钥交给哪个 ${command}`}
            value={own ? OWN : (edit?.path ?? "")}
            disabled={busy}
            onChange={({ target: { value } }) =>
              programs.choose(
                place,
                value === OWN
                  ? { path: "", own: true }
                  : { path: value, own: false },
              )
            }
          >
            {!edit && (
              <option value="">
                这台电脑上找到 {options.length} 个，选一个
              </option>
            )}
            {options.map((option) => (
              <option key={option} value={option}>
                {oneLine(option)}
              </option>
            ))}
            <option value={OWN}>都不是，自己填路径</option>
          </select>
        </label>
      )}
      {choosing && own && (
        <label>
          {options.length
            ? `填 ${command} 的完整路径`
            : `这台电脑上没有找到 ${command}，填它的完整路径`}
          <input
            aria-label={`${name} 要用的 ${command} 的完整路径`}
            placeholder={`以 / 开头，比如 /opt/tools/bin/${command}`}
            value={edit?.path ?? ""}
            disabled={busy}
            spellCheck={false}
            autoComplete="off"
            onChange={(event) =>
              programs.choose(place, { path: event.target.value, own: true })
            }
          />
          {edit?.path.trim() && !path && (
            <small className="warn-text">要写完整路径，以 / 开头。</small>
          )}
        </label>
      )}
      {choosing && others.length > 0 && (
        <small className="warn-text">
          这里的 {others.join("、")} 也用 {command}，会一起
          {selected
            ? "换成这一个。其中放行过的会失效，要再重新放行一次。"
            : "用这一个。"}
        </small>
      )}
      {choosing && selected && (
        <div className="release-which">
          <small>
            现在用的是 <PathText path={selected} />
          </small>
          <button
            type="button"
            aria-label={`${name} 不换程序了`}
            disabled={busy}
            onClick={() => programs.choose(place, null)}
          >
            不换了
          </button>
        </div>
      )}
      {(!released || choosing) && (
        <>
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
        </>
      )}
      {error && !programs.changed(place) && (
        <small className="warn-text">
          现在不能放行：
          <Said text={error} />
        </small>
      )}
    </div>
  );
}
