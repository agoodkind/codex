#!/usr/bin/env node
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { createModel, question, answer } from "./model.mjs";
import { randomBytes } from "node:crypto";
import { EventEmitter, once } from "node:events";
import { execFile, execFileSync, spawn } from "node:child_process";
import { promisify } from "node:util";
import { createInterface } from "node:readline";
import WebSocket from "ws";
import pty from "node-pty";
import xterm from "@xterm/headless";

const runFile = promisify(execFile);

assert.equal(process.platform, "darwin");
assert.equal(process.arch, "arm64");
const args = process.argv.slice(2);
assert(
  args.length <= 1 &&
    ["--smoke", "--foreground", "--background", undefined].includes(args[0]),
  "Use [--smoke|--foreground|--background]",
);
const smoke = args[0] === "--smoke";
const modes =
  args.length && !smoke ? [args[0].slice(2)] : ["foreground", "background"];
const sources = (smoke ? ["A"] : ["A", "B", "C"]).map((suffix) => {
  const name = "CODEX_BUILD_" + suffix;
  assert(process.env[name], "Set " + name + " to the package directory");
  return fs.realpathSync(process.env[name]);
});
const host = execFileSync(
  "docker",
  ["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"],
  { encoding: "utf8" },
).trim();
assert.match(host, /^unix:\/\/\//, "Select a local Docker context");
const key = randomBytes(8).toString("hex");
const names = ["192", "64"].map((size) => "codex-" + key + "-" + size);
const root = import.meta.dirname;
process.umask(0o077);
const scratch = "/Volumes/Scratch/tmp";
const home = fs.mkdtempSync(
  path.join(fs.existsSync(scratch) ? scratch : os.tmpdir(), "live-"),
);
const cwd = path.join(home, "work");
const codex = path.join(home, ".codex");
const pkg = path.join(codex, "packages/agoodkind");
const daemon = path.join(codex, "app-server-daemon");
const socket = path.join(codex, "app-server-control/app-server-control.sock");
const selectLink = path.join(pkg, "current");
const managed = path.join(
  codex,
  "packages/app-server-daemon/current/bin/codex",
);
assert(Buffer.byteLength(socket) < 104);
const env = {
  HOME: home,
  CODEX_HOME: codex,
  CODEX_SQLITE_HOME: codex,
  TMPDIR: path.join(home, "tmp"),
  USER: os.userInfo().username,
  PATH: "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin",
  SHELL: "/bin/zsh",
  TERM: "xterm-256color",
  LANG: "en_US.UTF-8",
  CODEX_APP_SERVER_MANAGED_CONFIG_PATH: path.join(codex, "managed_config.toml"),
  HTTP_PROXY: "http://127.0.0.1:9",
  HTTPS_PROXY: "http://127.0.0.1:9",
  NO_PROXY: "127.0.0.1,localhost",
  DOCKER_HOST: host,
  RUST_MIN_STACK: "16777216",
};
for (const dir of [cwd, env.TMPDIR, pkg, daemon, path.dirname(socket)])
  fs.mkdirSync(dir, { recursive: true });
const opts = { cwd, env, encoding: "utf8", timeout: 105000 };
const runDocker = (...args) =>
  execFileSync("docker", ["--host", host, ...args], opts).trim();
const write = (file, data) => fs.writeFileSync(file, JSON.stringify(data));
const read = (file) => JSON.parse(fs.readFileSync(file, "utf8"));
const pid = () => read(path.join(daemon, "daemon.pid")).pid;
const elapsed = () => new Date().toISOString();
const trace = (event, detail = {}) =>
  console.log(JSON.stringify({ at: elapsed(), event, ...detail }));

const observe = path.join(home, "observe");
const builds = [];
function prepare() {
  // The node-pty tarball omits the execute bit on the macOS helper.
  fs.chmodSync(
    path.join(
      root,
      "node_modules/node-pty/prebuilds/darwin-arm64/spawn-helper",
    ),
    0o700,
  );
  execFileSync(
    "clang",
    ["-Wall", "-Werror", path.join(root, "observe.c"), "-o", observe],
    opts,
  );
  runDocker("image", "inspect", "alpine:latest");
  fs.copyFileSync(
    path.join(root, "container.sh"),
    path.join(cwd, "container.sh"),
  );
  for (const source of sources) {
    const {
      version: ver,
      target,
      entrypoint,
    } = read(path.join(source, "codex-package.json"));
    assert.equal(entrypoint, "bin/codex");
    assert.equal(target, "aarch64-apple-darwin");
    assert.match(ver, /^\d+\.\d+\.\d+\+ag\.\d+$/);
    assert(
      !builds.some((build) => build.ver === ver),
      "Provide packages with distinct versions",
    );
    const dir = path.join(pkg, "package-" + builds.length, "v" + ver);
    fs.cpSync(source, dir, {
      recursive: true,
      mode: fs.constants.COPYFILE_FICLONE,
      verbatimSymlinks: true,
    });
    const bin = path.join(dir, entrypoint);
    assert.equal(fs.realpathSync(bin), bin);
    assert.equal(
      execFileSync(bin, ["--version"], opts).trim(),
      "codex-cli " + ver,
    );
    builds.push({ dir, ver, bin });
  }
  select(builds[0]);
  // Use the local package selection and skip scheduled release checks.
  write(path.join(pkg, "last-update-check.json"), {
    at: elapsed(),
    server: builds.at(-1).ver,
  });
  write(path.join(daemon, "settings.json"), {
    shutdownGraceSeconds: 0,
    updater: { autoUpdateEnabled: false },
  });
  write(path.join(codex, "auth.json"), {
    OPENAI_API_KEY: randomBytes(16).toString("hex"),
    tokens: null,
    last_refresh: null,
  });
  write(path.join(codex, "version.json"), {
    latest_version: builds[0].ver.split("+")[0],
    last_checked_at: elapsed(),
    dismissed_version: null,
  });
}
function select(build) {
  fs.symlinkSync(path.relative(pkg, build.dir), selectLink + ".next");
  fs.renameSync(selectLink + ".next", selectLink);
}
const events = new EventEmitter();
const signal = () => events.emit("change");
let failure,
  done = false,
  started = false,
  thread,
  observer,
  activeBuild,
  pendingUpdate;
function fail(err) {
  if (!done && !failure) {
    failure = err;
    signal();
  }
}
async function until(label, predicate, timeout = 105000) {
  const deadline = AbortSignal.timeout(timeout);
  while (true) {
    if (failure) throw failure;
    const val = predicate();
    if (val) return val;
    try {
      await once(events, "change", { signal: deadline });
    } catch {
      throw Error("Timed out waiting for " + label);
    }
  }
}

const watchers = new Set();
function identity(row) {
  const [pid, start, bin] = row.split("\t");
  assert(start && bin, "Missing process identity");
  return { pid: Number(pid), start, bin };
}
function inspect(pid) {
  return identity(execFileSync(observe, ["process", String(pid)], opts).trim());
}
function cliChild(pid) {
  const rows = execFileSync(observe, ["children", String(pid)], opts)
    .trim()
    .split("\n");
  const ids = rows.filter((line) => line.endsWith("/bin/codex")).map(identity);
  assert.equal(ids.length, 1, "Expected one CLI child");
  return ids[0];
}
async function watchProcess(previous, event) {
  const proc = spawn(observe, [event, String(previous.pid)], {
    cwd,
    env,
    stdio: ["ignore", "pipe", "inherit"],
  });
  watchers.add(proc);
  let observed = false;
  proc.on("error", fail);
  proc.on("exit", (code) => {
    watchers.delete(proc);
    if (code !== 0) fail(Error("Cannot observe PID " + previous.pid));
    else {
      observed = true;
      trace(event, previous);
      signal();
    }
  });
  const lines = createInterface({ input: proc.stdout });
  let armed;
  lines.once("line", (line) => {
    armed = line;
    signal();
  });
  await until(event + " notification registration", () => armed);
  assert.deepEqual(identity(armed), previous);
  return () => until(event + " of " + previous.pid, () => observed);
}
const terminals = [];
async function launch(mode) {
  const screen = new xterm.Terminal({
    cols: 170,
    rows: 120,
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
    activeBuild.bin,
    ["--remote", "unix://" + socket, "--no-alt-screen"],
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
    countdown: false,
    exited: false,
  };
  terminals.push(terminal);
  client.onData((data) => {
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
  const name = "test-" + mode;
  client.write("/rename " + name + "\r");
  await until("saved conversation", () => panel().includes("· " + name));
  const launcher = inspect(client.pid);
  assert.equal(launcher.bin, activeBuild.bin);
  trace("CLI started", { mode, launcher });
  if (mode === "background") {
    client.write("probe-question\r");
    await until("question", () => panel().includes(question));
    client.write("\x1b[200~" + answer + "\x1b[201~");
    await until("typed answer", () => panel().includes(answer));
    // Send focus loss exactly once, before either upgrade.
    client.write("\x1b[O");
  } else client.write("\x1b[I");
  return terminal;
}

async function verifyRestart(terminal, next) {
  const { client, panel, mode } = terminal;
  await terminal.waitExec();
  if (terminal.waitExit) await terminal.waitExit();
  const preserved = mode === "background" ? answer : terminal.draft;
  await until(
    "restored " + mode + " input",
    () => panel().includes(preserved) && panel().includes(terminal.thread),
  );
  const child = cliChild(client.pid);
  const launcher = inspect(client.pid);
  assert.equal(child.bin, next.bin);
  assert.equal(launcher.bin, next.bin);
  assert.equal(terminal.countdown, mode === "foreground", mode + " countdown");
  if (mode === "background") {
    for (const label of [question, "Boston", "Dallas"])
      assert(panel().includes(label), "Missing " + label);
    assert.equal(counts.get("probe-question"), 1);
  } else {
    client.write("\x15");
    await until("cleared draft", () => !panel().includes(preserved));
  }
  trace("CLI upgraded", {
    launcher,
    child,
    mode,
    countdown: terminal.countdown,
  });
}

const fixture = createModel({ names, runDocker, signal, fail, trace });
const { model, counts, sessions } = fixture;
let foreground, background, dockerThread, inFlight;
let sequence = 0;
async function connect() {
  const ws = new WebSocket("ws+unix://" + socket + ":/", {
    handshakeTimeout: 5000,
  });
  const replies = new Map(),
    completed = new Map();
  ws.on("error", (err) => {
    replies.set("error", err);
    signal();
  });
  ws.on("close", signal);
  ws.on("message", (raw) => {
    const m = JSON.parse(raw);
    if (m.id !== undefined) replies.set(m.id, m);
    if (m.method === "turn/completed")
      completed.set(m.params.turn.id, m.params.turn);
    signal();
  });
  await once(ws, "open", { signal: AbortSignal.timeout(6000) });
  const rpc = async (method, params) => {
    const id = ++sequence;
    ws.send(JSON.stringify({ method, id, params }));
    const m = await until(method, () => {
      if (replies.has(id)) return replies.get(id);
      if (replies.has("error")) throw replies.get("error");
      if (ws.readyState !== WebSocket.OPEN)
        throw Error("Connection closed during " + method);
    });
    if (m.error) throw Error(method + " failed: " + m.error.message);
    return m.result;
  };
  await rpc("initialize", {
    clientInfo: { name: "continuity_observer", version: "0.1.0" },
    capabilities: { experimentalApi: true },
  });
  ws.send(JSON.stringify({ method: "initialized" }));
  const start = async (id, prompt) =>
    (
      await rpc("turn/start", {
        threadId: id,
        input: [{ type: "text", text: prompt }],
      })
    ).turn.id;
  const finish = async (id) => {
    const t = await until("model completion", () => completed.get(id));
    assert.equal(t.status, "completed", JSON.stringify(t.error));
    return t;
  };
  const turns = async (id) =>
    (await rpc("thread/read", { threadId: id, includeTurns: true })).thread
      .turns;
  return { ws, rpc, start, finish, turns };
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
    () => !panel().includes("esc to interrupt") && panel().includes("to close"),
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
async function dockerTurn(prompt) {
  const id = await observer.start(dockerThread, prompt);
  await observer.finish(id);
  const turns = await observer.turns(dockerThread);
  assert.equal(turns.at(-1).id, id);
  assert(JSON.stringify(turns.at(-1)).includes("reply-" + prompt));
  trace("docker turn passed", { prompt, id });
}

let baseline;
async function check(phase) {
  assert(fixture.active, "The model did not keep the stream open");
  assert.equal(counts.get("probe-hold"), 1);
  const active = (await observer.turns(thread)).at(-1);
  assert.equal(active.id, inFlight);
  assert.equal(active.status, "inProgress");
  if (background) assert.equal(counts.get("probe-question"), 1);
  const listed = (
    await observer.rpc("thread/backgroundTerminals/list", {
      threadId: dockerThread,
    })
  ).data;
  assert.equal(listed.length, names.length);
  const jobs = names.map((name, index) => {
    const entry = listed.find((x) => x.command.includes(name));
    assert.equal(entry.processId, String(sessions[index]));
    const docker = inspect(
      Number(fs.readFileSync(path.join(cwd, name + ".pid"), "utf8")),
    );
    assert.equal(path.basename(docker.bin), "docker");
    const [container] = JSON.parse(runDocker("inspect", name));
    assert(container.State.Running);
    assert.equal(container.RestartCount, 0);
    return {
      id: container.Id,
      pid: container.State.Pid,
      started: container.State.StartedAt,
      docker,
      session: entry.processId,
      item: entry.itemId,
    };
  });
  if (baseline) assert.deepEqual(jobs, baseline);
  else baseline = jobs;
  trace("live operations", { phase, thread, inFlight, jobs });
}
async function daemonRun(build, action, ...args) {
  const { stdout } = await runFile(
    build.bin,
    ["app-server", "daemon", action, ...args],
    { ...opts, timeout: 240000 },
  );
  const status = JSON.parse(stdout);
  const executable = status.managedCodexPath;
  if (executable) assert(executable.startsWith(codex + "/"));
  return status;
}

async function upgrade(index) {
  const next = builds[index];
  const previous = inspect(pid());
  assert.equal(previous.bin, fs.realpathSync(managed));
  const exited = await watchProcess(previous, "exit");
  for (const terminal of terminals) {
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
    await until(
      "handoff routing",
      () =>
        completed ||
        (fs.existsSync(journal) && read(journal).phase === "routing"),
    );
    assert(!completed, "Missed the handoff routing phase");
    fixture.delta();
    await side("during" + index);
    await ptySide("during" + index);
    await until(
      "updater completion while original HTTP stream remains open",
      () => completed,
    );
    assert.equal((await pendingUpdate).installedVersion, next.ver);
  } catch (error) {
    if (fs.existsSync(journal)) {
      const { phase, source_pid, successor_pid } = read(journal);
      trace("handoff incomplete", {
        phase,
        source_pid,
        successor_pid,
        streamOpen: fixture.active,
      });
    }
    throw error;
  } finally {
    watch.close();
  }
  await exited();
  observer.ws.terminate();
  activeBuild = next;
  const replacement = inspect(pid());
  assert.notEqual(previous.pid, replacement.pid);
  assert.equal(replacement.bin, fs.realpathSync(managed));
  const status = await daemonRun(next, "version");
  assert.equal(status.status, "running");
  assert.equal(status.managedCodexVersion, next.ver);
  assert(!status.handoff);
  const result = read(path.join(daemon, "daemon.handoff.last.json"));
  assert.equal(result.sourcePid, previous.pid);
  assert.equal(result.successorPid, replacement.pid);
  assert.equal(result.outcome, "completed");
  trace("daemon promoted", {
    previous,
    replacement,
    version: status.managedCodexVersion,
  });
  observer = await connect();
  for (const threadId of [thread, dockerThread])
    await observer.rpc("thread/resume", { threadId });
  await check("daemon" + index);
  if (foreground) {
    foreground.draft = "preserved-draft-" + index;
    foreground.client.write(foreground.draft);
    await until("draft", () => foreground.panel().includes(foreground.draft));
  }
  select(next);
  await Promise.all([
    ...terminals.map((terminal) => verifyRestart(terminal, next)),
    side("cli" + index),
  ]);
  const marker = fixture.delta();
  if (foreground)
    await until("stream output on new CLI", () =>
      foreground.panel().includes(marker),
    );
  await dockerTurn("probe-send-" + index);
  await side("after" + index);
  await ptySide("after" + index);
  await check("CLI" + index);
}

async function main() {
  prepare();
  activeBuild = builds[0];
  trace("manual test", {
    modes,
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
  assert.equal(inspect(pid()).bin, fs.realpathSync(managed));
  observer = await connect();

  if (modes.includes("foreground")) foreground = await launch("foreground");
  if (modes.includes("background")) background = await launch("background");
  if (foreground) {
    thread = foreground.thread;
    await observer.rpc("thread/resume", { threadId: thread });
  } else thread = (await observer.rpc("thread/start", { cwd })).thread.id;
  dockerThread = (await observer.rpc("thread/start", { cwd })).thread.id;
  await dockerTurn("probe-start");
  await dockerTurn("probe-send-0");
  inFlight = await observer.start(thread, "probe-hold");
  await until("original HTTP response", () => fixture.active);
  if (foreground)
    await until("first output", () => foreground.panel().includes("marker0"));
  await check("initial");
  await side("before");
  await ptySide("before");
  if (!smoke) for (const index of [1, 2]) await upgrade(index);
  await check("before release");
  trace("release stream", { thread, inFlight });
  fixture.release();
  await observer.finish(inFlight);
  const turns = await observer.turns(thread);
  assert.equal(turns.at(-1).id, inFlight);
  assert.deepEqual(
    turns
      .at(-1)
      .items.filter((item) => item.type === "agentMessage")
      .map((item) => item.text),
    [fixture.expected],
  );
  if (background) {
    fixture.submitAnswer();
    background.client.write("\r");
    await until("accepted answer", () =>
      background.panel().includes("reply-probe-question"),
    );
    assert.equal(counts.get("probe-question"), 2);
  }
  assert.equal(counts.get("probe-hold"), 1);
  for (const session of sessions) {
    const result = await observer.rpc("thread/backgroundTerminals/terminate", {
      threadId: dockerThread,
      processId: String(session),
    });
    assert.equal(result.terminated, true);
  }
  if (failure) throw failure;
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
  for (const watcher of watchers) watcher.kill();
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
  if (activeBuild) {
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
  fs.rmSync(home, { recursive: true, force: true });
}
for (const event of ["SIGINT", "SIGTERM"])
  process.on(event, () => fail(Error(event)));
try {
  await main();
} finally {
  await cleanup();
}
trace(smoke ? "SMOKE PASS" : "PASS", {
  updates: builds.length - 1,
  counts: Object.fromEntries(counts),
});
