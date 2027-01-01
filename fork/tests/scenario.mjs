import assert from "node:assert/strict";

export function updateScenario(argv) {
  const args = [...argv];
  const editors = args.includes("--editors");
  if (editors) args.splice(args.indexOf("--editors"), 1);
  const messaging = args.includes("--messaging");
  if (messaging) args.splice(args.indexOf("--messaging"), 1);
  const daemonOnly = args.includes("--daemon-only");
  if (daemonOnly) args.splice(args.indexOf("--daemon-only"), 1);
  const legacy = args.includes("--legacy");
  if (legacy) args.splice(args.indexOf("--legacy"), 1);
  const decisions = args.includes("--decisions");
  if (decisions) args.splice(args.indexOf("--decisions"), 1);
  assert(
    args.length <= 1 &&
      ["--smoke", "--foreground", "--background", undefined].includes(args[0]),
    "Use [--legacy] [--decisions] [--messaging|--editors] [--daemon-only] [--smoke|--foreground|--background]",
  );
  const smoke = args[0] === "--smoke";
  assert(
    !legacy || (daemonOnly && args[0] === "--foreground" && !decisions),
    "Use --legacy with --foreground --daemon-only to test a previous release.",
  );
  assert(
    !messaging || (!legacy && !decisions && (!args.length || smoke)),
    "Use --messaging alone or with --smoke or --daemon-only.",
  );
  assert(
    !editors ||
      (!messaging && !legacy && !decisions && (!args.length || smoke)),
  );
  const modes = editors
    ? ["split", "plan", "background"]
    : messaging
      ? ["messaging"]
      : args.length && !smoke
        ? [args[0].slice(2)]
        : ["foreground", "background"];
  return { editors, messaging, daemonOnly, legacy, decisions, smoke, modes };
}
