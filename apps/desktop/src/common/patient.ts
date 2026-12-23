import { ServiceError } from "../api";

/**
 * Reads take the same short lock on the machine as everything else, so one can answer `busy`
 * while another runs. A read is asked again for a while before anyone is told; a change never
 * is.
 */
export async function patient<T>(read: () => Promise<T>): Promise<T> {
  for (let tries = 0; ; tries++) {
    try {
      return await read();
    } catch (error) {
      const busy = error instanceof ServiceError && error.code === "busy";
      if (!busy || tries === 40) throw error;
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
  }
}
