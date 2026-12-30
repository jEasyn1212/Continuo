/** Everything a page may import from the shell. See docs/m1-interfaces.md §12.13. */
export {
  call, // reads only; changes go through `useLocalAction`
  desktopAvailable,
  lastCheck,
  onChecked,
  ServiceError,
  type Connection,
  type ConfirmationRequest,
  type LastCheck,
} from "../api";
export * from "../operations";
export * from "./agents";
export * from "./changes";
export * from "./confirm";
export * from "./connection";
export * from "./CopyLine";
export * from "./DiffView";
export * from "./drafts";
export * from "./effects";
export * from "./errors";
export * from "./Fold";
export * from "./decisions";
export * from "./held";
export * from "./Markdown";
export * from "./Modal";
export * from "./PathText";
export * from "./patient";
export * from "./plain";
export * from "./ReadsAlong";
export * from "./ReleaseMany";
export * from "./ReleaseProgram";
export * from "./requests";
export * from "./saveStates";
export * from "./settled";
export * from "./shell";
export * from "./stopped";
export * from "./TakeoverPlan";
export * from "./links";
export * from "./ui";
export * from "./unread";
export * from "./unresolved";
export * from "./VariableForm";
export * from "./visible";
