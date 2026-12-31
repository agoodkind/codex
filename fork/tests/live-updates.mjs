#!/usr/bin/env node
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { createModel, question, answer } from "./model.mjs";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { execFileSync } from "node:child_process";
import { managedTest } from "./managed.mjs";
import { pendingApprovals } from "./decisions.mjs";
import pty from "node-pty";
import xterm from "@xterm/headless";

const args = process.argv.slice(2);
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
  !editors || (!messaging && !legacy && !decisions && (!args.length || smoke)),
);
const modes = editors
  ? ["split", "plan", "background"]
  : messaging
    ? ["messaging"]
    : args.length && !smoke
      ? [args[0].slice(2)]
      : ["foreground", "background"];
const key = randomBytes(8).toString("hex");
const names = ["1", "2"].map((size) => "codex-" + key + "-" + size);
const runtime = managedTest(
  smoke,
  legacy || ((editors || messaging) && !process.env.CODEX_BUILD_C),
  legacy,
);
const {
  cwd,
  env,
  opts,
  home,
  codex,
  daemon,
  socket,
  cliPath,
  inspectDaemon,
  verifyInstallation,
  root,
  read,
  trace,
  observe,
  builds,
  signal,
  fail,
  until,
  identity,
  inspect,
  watchProcess,
  connect,
  daemonRun,
  verifyCut,
} = runtime;
const runDocker = (...args) =>
  execFileSync("docker", ["--host", env.DOCKER_HOST, ...args], opts).trim();
function prepare() {
  // The node-pty tarball omits the execute bit on the macOS helper.
  fs.chmodSync(
    path.join(
      root,
      "node_modules/node-pty/prebuilds/darwin-arm64/spawn-helper",
    ),
    0o700,
  );
  if (!messaging && !editors) {
    const host = execFileSync(
      "docker",
      ["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"],
      { encoding: "utf8" },
    ).trim();
    assert.match(host, /^unix:\/\/\//, "Select a local Docker context");
    env.DOCKER_HOST = host;
    runDocker("image", "inspect", "alpine:latest");
    fs.copyFileSync(
      path.join(root, "container.sh"),
      path.join(cwd, "container.sh"),
    );
  }
  fs.copyFileSync(path.join(root, "echo.sh"), path.join(cwd, "echo.sh"));
  runtime.prepare();
}
let done = false,
  started = false,
  thread,
  observer,
  activeBuild,
  pendingUpdate;
function cliChild(pid) {
  const rows = execFileSync(observe, ["children", String(pid)], opts)
    .trim()
    .split("\n");
  const ids = rows.filter((line) => line.endsWith("/bin/codex")).map(identity);
  assert.equal(ids.length, 1, "Expected one CLI child");
  return ids[0];
}
const terminals = [];
async function launch(mode, name = "test-" + mode) {
  const screen = new xterm.Terminal({
    cols: editors ? 180 : 116,
    rows: 36,
    allowProposedApi: true,
    scrollback: 1000,
  });
  function panel() {
    const b = screen.buffer.active;
    return Array.from(
      { length: screen.rows },
      (_, i) => b.getLine(b.baseY + i)?.translateToString(true) ?? "",
    )
      .join("\n")
      .trim();
  }

  const client = pty.spawn(
    cliPath(activeBuild),
    [
      "--remote",
      "unix://" + socket,
      ...(editors
        ? ["-c", "features.tui_workspace=true"]
        : ["--no-alt-screen"]),
      ...(daemonOnly ? ["-c", "check_for_update_on_startup=false"] : []),
      ...(mode === "messaging" ? ["--ask-for-approval", "on-request"] : []),
    ],
    { cwd, env, cols: screen.cols, rows: screen.rows, name: "xterm-256color" },
  );
  client.onExit(({ exitCode, signal }) => {
    terminal.exited = true;
    fail(Error("Terminal exited " + (signal || exitCode)));
  });
  screen.onData((data) => {
    if (!done && data !== "\x1b[I" && data !== "\x1b[O") client.write(data);
  });
  screen.parser.registerCsiHandler({ prefix: "?", final: "u" }, () => {
    client.write("\x1b[?0u");
    return true;
  });
  for (const [n, color] of [
    [10, "ffff"],
    [11, "0000"],
  ])
    screen.parser.registerOscHandler(n, (data) => {
      if (data === "?")
        client.write(
          "\x1b]" + n + ";rgb:" + color + "/" + color + "/" + color + "\x1b\\",
        );
      return true;
    });

  const terminal = {
    mode,
    client,
    panel,
    screen,
    stream: [],
    countdown: false,
    exited: false,
  };
  terminals.push(terminal);
  client.onData((data) => {
    if (process.env.CODEX_TEST_CAPTURE_DIR) terminal.stream.push(data);
    if (!done)
      screen.write(data, () => {
        if (panel().includes("F6 to postpone")) terminal.countdown = true;
        signal();
      });
  });
  terminal.thread = await until(
    "initial thread",
    () => panel().match(/\b[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\b/)?.[0],
  );
  client.write("/rename " + name + "\r");
  await until("saved conversation", () => panel().includes("· " + name));
  const launcher = inspect(client.pid);
  assert.equal(launcher.bin, cliPath(activeBuild));
  trace("CLI started", { mode, launcher });
  if (mode === "background") {
    client.write("probe-question\r");
    await until("question", () => panel().includes(question));
    client.write("\x1b[200~" + answer + "\x1b[201~");
    await until("typed answer", () => panel().includes(answer));
    const pending = (await observer.turns(terminal.thread)).at(-1);
    assert.equal(pending.status, "inProgress");
    terminal.questionTurn = pending.id;
    // Send focus loss exactly once, before either upgrade.
    client.write("\x1b[O");
  } else client.write("\x1b[I");
  return terminal;
}

async function verifyRestart(terminal, next) {
  const { client, panel, mode } = terminal;
  await terminal.waitExec();
  if (terminal.waitExit) await terminal.waitExit();
  const child = cliChild(client.pid);
  const launcher = inspect(client.pid);
  assert.equal(child.bin, cliPath(next));
  assert.equal(launcher.bin, cliPath(next));
  assert.equal(
    terminal.countdown,
    mode !== "background" || terminal.refocused === true,
    mode + " countdown",
  );
  if (mode === "background") {
    // The picker replaces the status line that displays the thread ID.
    execFileSync(observe, ["resume", String(child.pid), terminal.thread], opts);
    await until("restored background input", () => {
      const view = panel();
      return [question, "Boston", "Dallas", answer].every((label) =>
        view.includes(label),
      );
    });
    const pending = (await observer.turns(terminal.thread)).at(-1);
    assert.equal(pending.id, terminal.questionTurn);
    assert.equal(pending.status, "inProgress");
    assert.equal(counts.get("probe-question"), 1);
  } else if (editors) {
    await checkEditor(terminal);
  } else if (mode === "messaging") {
    await until("restored side chat", () => panel().includes(terminal.side));
  } else if (mode === "mentions" || mode === "recipient") {
    await until("restored main chat", () => panel().includes(terminal.thread));
  } else {
    const preserved = terminal.draft;
    await until(
      "restored foreground input",
      () => panel().includes(preserved) && panel().includes(terminal.thread),
    );
    client.write("\x15");
    await until("cleared draft", () => !panel().includes(preserved));
  }
  trace("CLI upgraded", {
    launcher,
    child,
    version: next.ver,
    mode,
    thread: terminal.thread,
    questionTurn: terminal.questionTurn,
    countdown: terminal.countdown,
  });
}

const approvals = decisions ? pendingApprovals(runtime) : undefined;
const fixture = createModel({
  names,
  runDocker,
  signal,
  fail,
  trace,
  approvals,
  smoke,
});
const { model, counts, sessions } = fixture;
let foreground, background, inFlight, codeThread;
let messenger, mentions, recipient;

async function startDestination(phase, name) {
  if (phase === "before" && !smoke) {
    recipient = await launch("recipient", name);
    recipient.client.write("probe-target-before\r");
    await until("recipient ready", () =>
      recipient.panel().includes("reply-probe-target-before"),
    );
    const [first] = await observer.turns(recipient.thread);
    return { target: { id: recipient.thread }, first: first.id };
  }
  const { thread: target } = await observer.rpc("thread/start", { cwd });
  assert.notEqual(target.id, messenger.thread);
  assert.notEqual(target.id, messenger.side);
  const first = await observer.start(target.id, "probe-target-" + phase);
  await observer.finish(first);
  await observer.rpc("thread/name/set", { threadId: target.id, name });
  return { target, first };
}

async function selectChat({ client, panel }, prompt, query, name, browse = false) {
  client.write(prompt + " @" + (browse ? "" : query));
  // Older releases open All Results and put Chats last.
  const tabs = await until(
    "chat picker tabs",
    () => panel().match(/Chats +All Results|All Results .*Chats/),
    15000,
  );
  const startsOnChats = tabs[0].startsWith("Chats");
  if (browse !== startsOnChats) {
    client.write(browse ? "\x1b[D" : "\x1b[C");
  }
  if (browse) {
    await until(
      "recent chat " + name,
      () => panel().split("All Results").at(1)?.includes(name),
      15000,
    );
    client.write(query);
  }
  await until(
    "chat picker result " + name,
    () => {
      const picker = panel().split("All Results").at(1);
      return picker?.includes(name) && picker.includes(prompt + " @" + query);
    },
    15000,
  );
  client.write("\r");
  await until(
    "selected chat " + name,
    () => panel().includes(prompt + " @" + name),
    15000,
  );
}

const destinationName = "resume-engine-ci-cutover";

async function checkChatTools(threadId) {
  const { data: daemonData } = await observer.rpc("mcpServerStatus/list", {
    threadId,
    serverName: "codex_threads",
    detail: "toolsAndAuthOnly",
  });
  const tools = daemonData.find((server) => server.name === "codex_threads");
  assert.equal(tools?.runtimeStatus, "connected");
  assert(tools.tools.read_thread && tools.tools.send_message_to_thread);
  const { data: tuiData } = await observer.rpc("mcpServerStatus/list", {
    threadId,
    serverName: "codex_tui",
    detail: "toolsAndAuthOnly",
  });
  const tuiTools = tuiData.find((server) => server.name === "codex_tui");
  if (tuiTools) {
    assert(!tuiTools.tools.read_thread && !tuiTools.tools.send_message_to_thread);
  }
}

async function checkMention(phase, recovering) {
  const { client, panel } = mentions;
  const prompt = "probe-mention-" + phase;
  await selectChat(mentions, prompt, "resume-engi", destinationName, !recovering);
  await checkChatTools(mentions.thread);
  if (recovering) {
    const turn = (await observer.turns(mentions.thread)).at(-1);
    assert.equal(turn.status, "inProgress");
    assert.notEqual(turn.id, mentions.interrupted);
    fixture.confirmInterruption(messenger.thread);
    await until("restored main turn", () =>
      panel().includes("reply-" + recovering),
    );
  }
  client.write("\r");
  await until("main chat read " + phase, () =>
    panel().includes("reply-" + prompt),
  );
  assert.equal(counts.get(prompt), 2);
  trace("main chat read the selected conversation", {
    phase,
    source: mentions.thread,
  });
}

async function checkMessaging(phase) {
  const { client, panel } = messenger;
  const prompt = "probe-message-" + phase;
  const receipt = "probe-received-" + phase;
  const query = "handoff" + phase;
  const name = query + "-destination";
  const { target, first } = await startDestination(phase, name);
  await selectChat(messenger, prompt, query, name);
  client.write("\r");
  await until("send approval", () => panel().includes("1. Allow"));
  client.write("\r");
  await until(
    "message receipt",
    () => panel().includes("reply-" + prompt) && counts.has(receipt),
  );
  const turns = await observer.turns(target.id);
  assert.equal(turns.length, 2);
  assert.equal(turns[0].id, first);
  const interrupt = phase === "before" && !smoke;
  if (interrupt) {
    recipient.original = turns[1].id;
    await until("recipient command", () => fixture.pending(receipt));
    assert.equal(turns[1].status, "inProgress");
  } else {
    await observer.finish(turns[1].id);
  }
  const [sent] = turns[1].items;
  assert.equal(sent.name, "send_message_to_thread");
  assert.equal(sent.namespace, "codex_threads");
  assert(
    sent.output.includes(
      "<source_thread_id>" + messenger.side + "</source_thread_id>",
    ),
  );
  assert(sent.output.includes("<input>" + receipt + "</input>"));
  assert.equal(counts.get(receipt), interrupt ? 2 : 1);
  const parent = await observer.turns(messenger.thread);
  assert.equal(parent.length, phase === "before" ? 1 : 2);
  assert.equal(parent[0].id, messenger.parentTurn);
  if (phase !== "before") {
    assert.equal(counts.get("probe-received-recovery"), 1);
    const [received] = parent[1].items;
    assert.equal(received.name, "send_message_to_thread");
    assert(received.output.includes("<input>probe-received-recovery</input>"));
    assert(
      received.output.includes(
        "<source_thread_id>" + messenger.side + "</source_thread_id>",
      ),
    );
  }
  // History recovery reopens unfinished chats. The idle parent can remain unloaded.
  await checkChatTools(messenger.side);
  if (phase === "before") await checkChatTools(messenger.thread);
  trace("side chat message received", {
    phase,
    source: messenger.side,
    target: target.id,
  });
}

async function codeMode(prompt) {
  const turn = await observer.start(codeThread, prompt);
  await observer.finish(turn);
  assert.equal(counts.get(prompt), 2);
}
async function ptySide(phase) {
  if (!foreground) return;
  const { client, panel } = foreground;
  const prompt = "probe-side-pty" + phase;
  client.write("/side " + prompt + "\r");
  await until(
    "side reply",
    () =>
      panel().includes("reply-" + prompt) ||
      panel().includes("Failed to start side conversation"),
  );
  const result = panel();
  if (result.includes("Failed to start side conversation"))
    throw Error(
      result
        .slice(result.indexOf("Failed to start side conversation"))
        .split("\n")
        .slice(0, 2)
        .join(" "),
    );
  assert.equal(counts.get(prompt), 1);
  trace("PTY side passed", { phase });
  assert.equal(panel().split("reply-" + prompt).length, 2);
  await until(
    "idle side chat",
    () => !panel().includes("esc to interrupt") && panel().includes("to stop & leave"),
  );
  client.write("\x03");
  await until("back to parent", () => panel().includes(thread));
}
async function side(phase) {
  const prompt = "probe-side-" + phase;
  const fork = await observer.rpc("thread/fork", {
    threadId: thread,
    ephemeral: false,
    excludeTurns: true,
  });
  const id = fork.thread.id;
  assert.notEqual(id, thread);
  await observer.rpc("thread/inject_items", {
    threadId: id,
    items: [
      {
        type: "message",
        role: "developer",
        content: [{ type: "input_text", text: "side-marker-" + prompt }],
      },
    ],
  });
  const turn = await observer.start(id, prompt);
  await observer.finish(turn);
  const listed = await observer.turns(id);
  const messages = listed
    .find((item) => item.id === turn)
    .items.filter((item) => item.type === "agentMessage");
  assert.deepEqual(
    messages.map((item) => item.text),
    ["reply-" + prompt],
  );
  assert.equal(counts.get(prompt), 1);
  trace("side chat passed", { phase, id, turn });
  await observer.rpc("thread/unsubscribe", { threadId: id });
}
function capture(phase) {
  const directory = process.env.CODEX_TEST_CAPTURE_DIR;
  if (!directory) return;
  for (const terminal of terminals) {
    const { screen, stream, mode } = terminal;
    const name = path.join(directory, mode + "-" + phase);
    fs.writeFileSync(name + ".ansi", stream.join(""));
    const buffer = screen.buffer.active;
    const rows = Array.from(
      { length: screen.rows },
      (_, i) =>
        buffer.getLine(buffer.baseY + i)?.translateToString(false) ?? "",
    );
    fs.writeFileSync(name + ".txt", rows.join("\n"));
    fs.writeFileSync(
      name + ".json",
      JSON.stringify({
        cols: screen.cols,
        rows: screen.rows,
        thread: terminal.thread,
        version: activeBuild.ver,
      }),
    );
  }
}

function verifyReceipts(index) {
  const rows = fs
    .readFileSync(path.join(cwd, "received"), "utf8")
    .trim()
    .split("\n");
  assert.deepEqual(
    rows,
    Array.from({ length: index }, (_, i) => "received receipt-" + (i + 1)),
  );
  const launches = fs
    .readFileSync(path.join(cwd, "launches"), "utf8")
    .trim()
    .split("\n");
  assert.equal(launches.length, index, "Repeated shell command");
  for (const [i, name] of names.slice(0, index).entries()) {
    assert.deepEqual(runDocker("logs", name).trim().split(/\s+/), [
      "receipt-" + (i + 1),
    ]);
  }
  return Number(launches.at(-1).split(" ")[0]);
}

async function startWork(index) {
  fixture.begin(index);
  const prompt = "probe-cut-" + index;
  inFlight = await observer.start(thread, prompt);
  if (smoke) await observer.finish(inFlight);
  else {
    await until("unfinished model response", () => fixture.pending(prompt));
    if (foreground)
      await until("partial reply", () =>
        foreground.panel().includes("Waiting for receipt-" + index),
      );
  }
  const { data } = await observer.rpc("thread/backgroundTerminals/list", {
    threadId: thread,
  });
  assert.deepEqual(
    data.map((job) => job.processId).sort(),
    [...sessions].sort(),
  );
  assert.equal(data.length, 2);
  const shell = inspect(verifyReceipts(index));
  const docker = inspect(
    Number(fs.readFileSync(path.join(cwd, names[index - 1] + ".pid"), "utf8")),
  );
  assert.equal(path.basename(docker.bin), "docker");
  assert.equal(
    runDocker("inspect", "--format", "{{.State.Running}}", names[index - 1]),
    "true",
  );
  trace("commands running", { thread, inFlight, sessions, shell, docker });
  return Promise.all([shell, docker].map((job) => watchProcess(job, "exit")));
}

async function checkRecovery(index, exits) {
  const prompt = "probe-cut-" + index;
  await Promise.all(exits.map((wait) => wait()));
  await until("original response disconnected", () =>
    fixture.disconnected(prompt),
  );
  await observer.rpc("thread/resume", { threadId: thread });
  const { data } = await observer.rpc("thread/backgroundTerminals/list", {
    threadId: thread,
  });
  assert.deepEqual(
    data,
    [],
    "The replacement retained an interrupted terminal",
  );
  const initial = await observer.turns(thread);
  const interrupted = initial.find((turn) => turn.id === inFlight);
  assert(interrupted, "Missing original turn");
  verifyReceipts(index);
  if (legacy) {
    trace("legacy interruption", {
      thread,
      inFlight,
      status: interrupted.status,
    });
    assert.equal(counts.get(prompt), 5);
    return;
  }
  assert.equal(interrupted.status, "interrupted");
  await until("recovery instruction", () => counts.get(prompt) === 6, 30000);
  const continued = (await observer.turns(thread)).at(-1);
  assert.notEqual(continued.id, inFlight);
  assert.equal(continued.status, "inProgress");
  fixture.confirmInterruption();
  await observer.finish(continued.id);
  const turns = await observer.turns(thread);
  const last = turns.at(-1);
  assert.equal(last.id, continued.id);
  assert.equal(turns.at(-2).id, inFlight);
  assert.equal(last.status, "completed");
  assert.equal(counts.get(prompt), 7);
  assert.deepEqual(
    last.items
      .filter((item) => item.type === "agentMessage")
      .map((item) => item.text),
    ["reply-" + prompt],
  );
  verifyReceipts(index);
  trace("recovered once", { thread, inFlight, continued: continued.id });
}

async function checkRecipient() {
  await until(
    "recipient recovery without another message",
    () => recipient.panel().includes("I did not run it again."),
    30000,
  );
  const turns = await observer.turns(recipient.thread);
  assert.equal(turns.length, 3);
  assert.equal(turns[1].id, recipient.original);
  assert.equal(turns[1].status, "interrupted");
  assert.equal(turns[2].status, "completed");
  assert.notEqual(turns[2].id, recipient.original);
  const deliveries = turns.flatMap((turn) =>
    turn.items.filter((item) => item.name === "send_message_to_thread"),
  );
  assert.equal(deliveries.length, 1);
  assert.equal(counts.get("probe-received-before"), 3);
  const launches = fs.readFileSync(path.join(cwd, "launches"), "utf8");
  assert.match(launches, /^\d+ \d+\n$/);
  trace("recipient recovered once", {
    original: recipient.original,
    continued: turns[2].id,
  });
}

async function upgrade(index, exits) {
  const next = builds[index];
  const previous = inspectDaemon();
  const exited = await watchProcess(previous, "exit");
  const workerExits = [];
  for (const line of messaging || editors
    ? []
    : execFileSync(observe, ["children", String(previous.pid)], opts).split(
        "\n",
      )) {
    if (!line.endsWith("/bin/codex")) continue;
    const worker = identity(line);
    trace("source worker", worker);
    workerExits.push(await watchProcess(worker, "exit"));
  }
  for (const terminal of daemonOnly ? [] : terminals) {
    // The initial CLI becomes the launcher during the first restart.
    terminal.waitExec = await watchProcess(
      inspect(terminal.client.pid),
      "exec",
    );
    if (index > 1)
      terminal.waitExit = await watchProcess(
        cliChild(terminal.client.pid),
        "exit",
      );
    terminal.countdown = false;
  }
  const journal = path.join(daemon, "daemon.handoff.json");
  const watch = fs.watch(daemon, signal);
  trace("begin update", { version: next.ver, previous });
  pendingUpdate = daemonRun(next, "update", "--from-cli", "--yes");
  let completed = false;
  pendingUpdate.then(() => {
    completed = true;
    signal();
  }, fail);
  try {
    if (!legacy && !messaging && !editors) {
      await until("verified cutover", () => {
        if (completed) throw Error("Missed the cutover window");
        try {
          return Number.isSafeInteger(read(journal).cutover_started_ms);
        } catch (error) {
          if (error.code === "ENOENT") return false;
          throw error;
        }
      });
      await side("during" + index);
      await ptySide("during" + index);
      if (foreground && !daemonOnly) {
        foreground.draft = "preserved-draft-" + index;
        foreground.client.write(foreground.draft);
        await until("draft", () =>
          foreground.panel().includes(foreground.draft),
        );
      }
    }
    await until("updater completion", () => completed);
    assert.equal((await pendingUpdate).installedVersion, next.ver);
  } catch (error) {
    if (fs.existsSync(journal)) {
      const { phase, source_pid, successor_pid } = read(journal);
      trace("handoff incomplete", {
        phase,
        source_pid,
        successor_pid,
        streamOpen: fixture.pending("probe-cut-" + index),
      });
    }
    throw error;
  } finally {
    watch.close();
  }
  observer.ws.terminate();
  activeBuild = next;
  await verifyCut(previous, exited, next);
  await Promise.all(workerExits.map((wait) => wait()));
  observer = await connect();
  if (editors) {
    for (const terminal of terminals) {
      if (daemonOnly) await checkEditor(terminal);
      else await verifyRestart(terminal, next);
    }
    return;
  }
  if (messenger) {
    const active = "probe-active-" + index;
    await until("main chat recovery", () => counts.get(active) === 2);
    await observer.rpc("thread/resume", {
      threadId: mentions.thread,
      excludeTurns: true,
    });
    if (index === 1) {
      // Keep the recovered chat open. An idle resume can rebuild it with fresh tools.
      await until("side chat recovery", () => counts.get("probe-pause") === 2);
      await observer.rpc("thread/resume", {
        threadId: messenger.side,
        excludeTurns: true,
      });
    }
    // The old CLI can exit between displaying the approval and reading Enter.
    if (!daemonOnly) {
      await Promise.all([
        verifyRestart(messenger, next),
        verifyRestart(mentions, next),
        verifyRestart(recipient, next),
      ]);
    }
    await checkMention("daemon" + index, active);
    if (index === 1) {
      await until("approval from the recovered side chat", () =>
        messenger.panel().includes("1. Allow"),
      );
      messenger.client.write("\r");
      await until(
        "restored side turn",
        () =>
          messenger.panel().includes("reply-probe-pause") &&
          counts.has("probe-received-recovery"),
        30000,
      );
    }
    if (index === 1) await checkRecipient();
    await checkMessaging("daemon" + index);
    if (!daemonOnly) {
      await Promise.all([
        checkMessaging("cli" + index),
        checkMention("cli" + index),
      ]);
    }
    return;
  }
  await checkRecovery(index, exits);
  if (!legacy) {
    await observer.rpc("thread/resume", {
      threadId: codeThread,
      config: { "features.code_mode": true },
    });
    await codeMode("probe-read-" + index);
  }
  if (approvals) {
    await approvals.resume(observer);
    await approvals.check(observer, counts, "daemon" + index);
  }
  if (!legacy && foreground)
    await until("visible recovery", () =>
      foreground.panel().includes("reply-probe-cut-" + index),
    );
  capture("recovered-" + index);
  if (daemonOnly) {
    await side("after" + index);
    return;
  }
  await Promise.all([
    ...terminals.map((terminal) => verifyRestart(terminal, next)),
    side("cli" + index),
  ]);
  await side("after" + index);
  await ptySide("after" + index);
  capture("restarted-" + index);
}

async function checkEditor({ mode, panel }) {
  const expected = {
    split: ["main-draft", "side-draft"],
    plan: ["Implement this plan?", "› 3. No, stay in Plan mode"],
    background: [question, "Boston", "Dallas", answer],
  }[mode];
  await until(
    mode + " editor",
    () => {
      const screen = panel();
      return (
        expected.every((text) => screen.includes(text)) &&
        !screen.includes("Reconnecting to server") &&
        !screen.includes("Updating Codex")
      );
    },
    20000,
  );
}

async function checkEditors() {
  const split = await launch("split");
  const { client, panel } = split;
  client.write("probe-parent\r");
  await until(
    "parent reply",
    () => panel().includes("reply-probe-parent"),
    20000,
  );
  client.write("/side probe-side-ptyeditor\r");
  await until(
    "side reply",
    () => panel().includes("reply-probe-side-ptyeditor"),
    20000,
  );
  client.write("side-stash\x13side-draft");
  await until("side draft", () => panel().includes("side-draft"), 10000);
  client.write("\x1f");
  await until("parent focus", () => panel().includes(split.thread), 10000);
  client.write("main-stash\x13main-draft");
  await checkEditor(split);
  const plan = await launch("plan");
  plan.client.write("/plan probe-plan\r");
  await until(
    "plan decision",
    () => plan.panel().includes("Implement this plan?"),
    20000,
  );
  plan.client.write("\x1b[B\x1b[B");
  await checkEditor(plan);
  const form = await launch("background");
  for (let index = 1; index < builds.length; index++) {
    if (index === 2) {
      form.client.write("\x1b[I");
      form.refocused = true;
    }
    await upgrade(index);
    const pending = (await observer.turns(form.thread)).at(-1);
    assert.equal(pending.id, form.questionTurn);
    assert.equal(pending.status, "inProgress");
    assert.equal(counts.get("probe-question"), 1);
    capture("editors-" + index);
  }
  client.write("\x15probe-target-editor\r");
  await until(
    "main stash",
    () => panel().includes("main-stash") && panel().includes("side-draft"),
    10000,
  );
  client.write("\x1f\x15\x13");
  await until(
    "side stash",
    () => panel().includes("side-stash") && panel().includes("main-stash"),
    10000,
  );
  await until(
    "single follow-up",
    () => counts.get("probe-target-editor") === 1,
    10000,
  );
  plan.client.write("\r");
  await until(
    "plan declined",
    () => !plan.panel().includes("Implement this plan?"),
    10000,
  );
  assert.equal(counts.get("probe-plan"), 1);
  fixture.submitAnswer();
  form.client.write("\x1b[I\r");
  await until(
    "accepted answer",
    () => form.panel().includes("reply-probe-question"),
    20000,
  );
  assert.equal(counts.get("probe-question"), 2);
}

async function main() {
  if (process.env.CODEX_TEST_CAPTURE_DIR) {
    assert(
      path.isAbsolute(process.env.CODEX_TEST_CAPTURE_DIR),
      "Provide an absolute capture directory.",
    );
    fs.mkdirSync(process.env.CODEX_TEST_CAPTURE_DIR, {
      recursive: true,
      mode: 0o700,
    });
  }
  prepare();
  activeBuild = builds[0];
  trace("manual test", {
    modes,
    decisions,
    messaging,
    daemonOnly,
    versions: builds.map((build) => build.ver),
    smoke,
  });
  model.listen(0, "127.0.0.1");
  await once(model, "listening");
  const config = fs
    .readFileSync(path.join(root, "continuity.toml"), "utf8")
    .replace("PORT", String(model.address().port))
    .replace("WORKDIR", cwd);
  fs.writeFileSync(path.join(codex, "config.toml"), config);
  const status = await daemonRun(activeBuild, "start");
  started = true;
  assert.equal(status.managedCodexVersion, activeBuild.ver);
  await verifyInstallation(activeBuild);
  observer = await connect();

  if (editors) return checkEditors();
  if (messaging) {
    messenger = await launch("messaging");
    const { client, panel } = messenger;
    client.write("probe-parent\r");
    await until("main chat reply", () =>
      panel().includes("reply-probe-parent"),
    );
    messenger.parentTurn = (await observer.turns(messenger.thread))[0].id;
    client.write("/side probe-side-ptymessage\r");
    messenger.side = await until(
      "side chat ID",
      () =>
        panel().includes("reply-probe-side-ptymessage") &&
        panel()
          .match(/\b[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\b/g)
          ?.find((id) => id !== messenger.thread),
    );
    await checkMessaging("before");
    mentions = await launch("mentions");
    await startDestination("engine", destinationName);
    await checkMention("before");
    for (let index = 1; index < builds.length; index++) {
      fixture.begin(index);
      const active = "probe-active-" + index;
      mentions.client.write(active + "\r");
      await until("open main response", () => fixture.pending(active));
      mentions.interrupted = (await observer.turns(mentions.thread)).at(-1).id;
      if (index === 1) {
        messenger.client.write("probe-pause\r");
        await until("open side response", () => fixture.pending("probe-pause"));
      }
      await upgrade(index);
    }
    if (runtime.failure) throw runtime.failure;
    return;
  }
  if (modes.includes("foreground")) foreground = await launch("foreground");
  if (modes.includes("background")) background = await launch("background");
  if (foreground) {
    thread = foreground.thread;
    await observer.rpc("thread/resume", { threadId: thread });
  } else thread = (await observer.rpc("thread/start", { cwd })).thread.id;
  if (!legacy) {
    codeThread = (
      await observer.rpc("thread/start", {
        cwd,
        config: { "features.code_mode": true },
      })
    ).thread.id;
    await codeMode("probe-store");
    await codeMode("probe-read-0");
  }
  if (approvals) await approvals.start(observer);
  for (let index = 1; index <= (smoke ? 1 : builds.length - 1); index++) {
    const exits = await startWork(index);
    if (approvals) await approvals.check(observer, counts, "before" + index);
    await side("before" + index);
    await ptySide("before" + index);
    capture("before-" + index);
    if (smoke) {
      for (const session of sessions) {
        const result = await observer.rpc(
          "thread/backgroundTerminals/terminate",
          {
            threadId: thread,
            processId: session,
          },
        );
        assert.equal(result.terminated, true);
      }
      await Promise.all(exits.map((wait) => wait()));
    } else {
      await upgrade(index, exits);
    }
  }
  if (approvals) await approvals.answer(observer, counts);
  if (background) {
    fixture.submitAnswer();
    background.client.write("\r");
    await until("accepted answer", () =>
      background.panel().includes("reply-probe-question"),
    );
    assert.equal(counts.get("probe-question"), 2);
  }
  if (runtime.failure) throw runtime.failure;
  if (approvals) approvals.verifyLaunch();
}
async function stopTerminal(terminal) {
  const { client, screen } = terminal;
  if (!terminal.exited) {
    const closing = new Promise((resolve) => client.onExit(resolve));
    client.kill("SIGHUP");
    const forced = setTimeout(() => {
      if (!terminal.exited) client.kill("SIGKILL");
    }, 4000);
    await closing;
    clearTimeout(forced);
  }
  screen.dispose();
}
async function cleanup() {
  done = true;
  runtime.stopWatching();
  observer?.ws.terminate();
  model.close();
  model.closeAllConnections();
  await Promise.all(terminals.map(stopTerminal));
  if (pendingUpdate)
    await pendingUpdate.catch((error) => console.error(error.message));
  if (started) {
    const stop = await daemonRun(activeBuild, "stop");
    trace("isolated daemon stopped", { status: stop.status });
  }
  if (activeBuild && !messaging && !editors) {
    const existing = runDocker(
      "ps",
      "-a",
      "--filter",
      "name=codex-" + key,
      "--format",
      "{{.Names}}",
    ).split("\n");
    for (const name of existing)
      if (names.includes(name)) runDocker("rm", "-f", name);
  }
  fs.rmSync(home, { recursive: true, force: true, maxRetries: 3 });
}
for (const event of ["SIGINT", "SIGTERM"])
  process.on(event, () => fail(Error(event)));
try {
  await main();
} finally {
  try {
    if (messaging || editors) capture("final");
  } finally {
    await cleanup();
  }
}
trace(smoke ? "SMOKE PASS" : daemonOnly ? "DAEMON ONLY PASS" : "PASS", {
  updates: builds.length - 1,
  counts: Object.fromEntries(counts),
});
