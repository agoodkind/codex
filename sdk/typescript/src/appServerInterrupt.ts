import type { ServerNotification } from "../../../codex-rs/app-server-protocol/schema/typescript/ServerNotification";
import type { Message } from "./appServerConnection";
import { isSteerId } from "./appServerCorrelation";

export function waitForTurnInterrupt(
  turnId: string | undefined,
  announced: boolean,
  beforeReply: readonly Message[],
  interrupt: (id: string) => void,
  trackTools: (message: ServerNotification, turnId: string) => void,
  needsTurnStatus: boolean,
  threadId: () => string | undefined,
  attach: (handle: (message: Message) => void, fail: () => void) => void,
  detach: () => void,
  resume: () => void,
): Promise<boolean> {
  return new Promise((resolve) => {
    let state: "unsent" | "pending" | "accepted" | "rejected" = "unsent";
    const timer = setTimeout(() => done(state === "accepted"), 2000).unref();
    const done = (ok: boolean) => {
      clearTimeout(timer);
      detach();
      resolve(ok);
    };
    // The reply identifies our turn, but it can precede or follow activation.
    const early: ServerNotification[] = [];
    let completed = false;
    const observe = (message: Message) => {
      if (completed || "id" in message) return;
      const { params } = message;
      if (!params || !("threadId" in params) || params.threadId !== threadId()) return;
      if (!turnId) {
        early.push(message);
        return;
      }
      if (message.method === "turn/started" || message.method === "turn/completed") {
        if (message.params.turn.id !== turnId) return;
        if (message.method === "turn/started") announced = true;
        else completed = true;
      } else if (!("turnId" in params) || params.turnId !== turnId) return;
      trackTools(message, turnId);
    };
    for (const message of beforeReply) observe(message);
    const check = () => {
      if (!turnId || state === "pending") return;
      if (completed) return done(true);
      if (announced && state === "unsent") {
        state = "pending";
        interrupt(turnId);
      }
    };
    attach(
      (message) => {
        // Parallel tool requests can still arrive while the interrupt is in flight.
        // Only replies can acknowledge it. Never dispatch more calls during cancellation.
        if ("method" in message) observe(message);
        else if (isSteerId(message.id)) return;
        else if (!turnId && message.id === "turn/start") {
          if ("error" in message) return done(true);
          if (!("result" in message)) return done(false);
          const { turn } = message.result as { turn: { id: string; status: string } };
          if (typeof turn.id !== "string" || !turn.id) return done(false);
          turnId = turn.id;
          for (const item of early) observe(item);
          if (["completed", "failed", "interrupted"].includes(turn.status)) return done(true);
        } else {
          // Drain the targeted reply even if the turn finished just before the interrupt.
          if (state !== "pending" || !turnId || message.id !== "turn/interrupt") return done(false);
          if ("result" in message) state = "accepted";
          else if ("error" in message) state = "rejected";
          else return done(false);
          // The reply can precede turn/completed. Only its terminal status authorizes
          // resumed callbacks. A successful reply alone still confirms idle at timeout.
          if (!needsTurnStatus) return done(state === "accepted" || completed);
        }
        check();
      },
      () => done(false),
    );
    check();
    resume();
  });
}
