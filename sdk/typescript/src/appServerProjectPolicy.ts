import { toUSVString } from "node:util";
import type { ConfigReadResponse } from "../../../codex-rs/app-server-protocol/schema/typescript/v2/ConfigReadResponse";
import type { TurnStartParams } from "../../../codex-rs/app-server-protocol/schema/typescript/v2/TurnStartParams";
import type { Input } from "./thread";
import type { StartThreadOptions } from "./threadOptions";

export function appServerInput(
  input: Input,
  preserveInputOrder = false,
  isolation?: StartThreadOptions["isolatedDynamicTools"],
): TurnStartParams["input"] {
  const items: TurnStartParams["input"] = [];
  const parts: string[] = [];
  function addText(value: string) {
    // Like exec's stdin decoder, strip one BOM at the start of the whole prompt.
    let text = toUSVString(value);
    if (!parts.length) text = text.replace(/^\uFEFF/, "");
    parts.push(text);
    if (preserveInputOrder) items.push({ type: "text", text, text_elements: [] });
  }

  if (typeof input === "string") {
    addText(input);
  } else {
    for (const item of input) {
      if (item.type === "text") addText(item.text);
      else if (isolation) throw new Error("isolatedDynamicTools requires text input");
      else if (item.type === "local_image") items.push({ type: "localImage", path: item.path });
      else throw new Error("Unsupported input type");
    }
  }

  // Match Rust's str::trim. NEXT LINE is whitespace and a second BOM is content.
  const hasText = parts.some((text) => /\P{White_Space}/u.test(text));
  if (!hasText && !items.some((item) => item.type === "localImage")) return [];
  if (!preserveInputOrder && hasText) {
    items.push({ type: "text", text: parts.join("\n\n"), text_elements: [] });
  }
  return items;
}

export function trustKey(dir: string) {
  return process.platform === "win32" ? dir.replace(/[A-Z]/g, (c) => c.toLowerCase()) : dir;
}

export function hasSavedTrust({ projects }: ConfigReadResponse["config"], dir: string) {
  if (!projects || typeof projects !== "object" || Array.isArray(projects)) return false;
  const saved = projects[dir] ?? projects[trustKey(dir)];
  return saved && typeof saved === "object" && "trust_level" in saved && saved.trust_level;
}
