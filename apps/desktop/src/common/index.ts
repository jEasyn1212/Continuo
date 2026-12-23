/** Everything a page may import from the shell. See docs/m1-interfaces.md §12.13. */
export {
  call, // reads only; changes go through `useLocalAction`
  desktopAvailable,
  ServiceError,
  type Connection,
  type ConfirmationRequest,
} from "../api";
export * from "../operations";
export * from "./agents";
export * from "./confirm";
export * from "./connection";
export * from "./CopyLine";
export * from "./DiffView";
export * from "./drafts";
export * from "./errors";
export * from "./Markdown";
export * from "./Modal";
export * from "./requests";
export * from "./saveStates";
export * from "./shell";
export * from "./ui";
