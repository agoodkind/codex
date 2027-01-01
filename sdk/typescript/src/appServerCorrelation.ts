import type { Message } from "./appServerConnection";

// Startup requests are sequential. The server can interleave its own requests at any time.
export function startupRequests(
  finished: () => boolean,
  send: (message: { method: string; id: string; params: unknown }) => void,
) {
  let pending:
    | { id: string; resolve: (value: unknown) => void; reject: (err: Error) => void }
    | undefined;

  function request(id: string, params: unknown): Promise<unknown> {
    return new Promise((resolve, reject) => {
      if (finished()) throw new Error("App Server closed during initialization");
      pending = { id, resolve, reject };
      send({ method: id, id, params });
    });
  }

  function resolve(message: Extract<Message, { result: unknown }>) {
    if (!pending || message.id !== pending.id) return false;
    pending.resolve(message.result);
    pending = undefined;
    return true;
  }

  function reject(error?: Error) {
    // Use the local request ID. Server diagnostics can include sensitive config.
    pending?.reject(error ?? new Error(`App Server request failed: ${pending.id}`));
    pending = undefined;
  }

  return { request, resolve, reject };
}

export function isSteerId(id: string) {
  return typeof id === "string" && id.startsWith("turn/steer/");
}
