import { ServiceError } from "../common";

/**
 * Reads of this page take the same short lock on the machine, so two at once can answer
 * `busy`. A read is asked again a few times before anyone is told; a change never is.
 */
export async function patient<T>(read: () => Promise<T>): Promise<T> {
  for (let tries = 0; ; tries++) {
    try {
      return await read();
    } catch (error) {
      const busy = error instanceof ServiceError && error.code === "busy";
      if (!busy || tries === 8) throw error;
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
  }
}
