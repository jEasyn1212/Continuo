import { createContext, useContext, useMemo, type ReactNode } from "react";
import type { Connection } from "../api";
import type { Method } from "../operations";

/**
 * - `ready`: can be called here;
 * - `off`: this entry point was started without the permission (Web only);
 * - `not_provided`: the service has no code for it yet.
 */
export type Availability = "ready" | "off" | "not_provided";
interface Session {
  connection: Connection;
  can: (method: Method) => Availability;
}
const SessionContext = createContext<Session | null>(null);

export function ConnectionProvider({
  connection,
  children,
}: {
  connection: Connection;
  children: ReactNode;
}) {
  const value = useMemo<Session>(
    () => ({
      connection,
      can(method) {
        const operation = connection.operations.get(method);
        if (!operation) return "off";
        return operation.implemented ? "ready" : "not_provided";
      },
    }),
    [connection],
  );
  return (
    <SessionContext.Provider value={value}>{children}</SessionContext.Provider>
  );
}
/** Ask `can(method)` before showing a button, so no button is ever a dead end. */
export function useConnection(): Session {
  const session = useContext(SessionContext);
  if (!session) throw new Error("ConnectionProvider is missing");
  return session;
}
