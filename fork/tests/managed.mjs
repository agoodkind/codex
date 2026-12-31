import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { randomBytes } from "node:crypto";
import { EventEmitter, once } from "node:events";
import { execFile, execFileSync, spawn } from "node:child_process";
import { promisify } from "node:util";
import { createInterface } from "node:readline";
import WebSocket from "ws";
const runFile = promisify(execFile);

assert.equal(process.platform, "darwin");
assert.equal(process.arch, "arm64");
// The CLI does not restart into a package that contains links or unknown executables.
// Match the executables that Signer::for_path accepts in codex-daemon-updates.
function checkPackage(root) {
  const executables = [
    "bin/codex",
    "bin/codex-exec-server",
    "bin/codex-code-mode-host",
    "codex-path/rg",
    "codex-resources/voice/bin/codex-voice-host",
  ];
  const advice = " Use an unpacked release archive for " + root;
  for (const entry of fs.readdirSync(root, {
    recursive: true,
    withFileTypes: true,
  })) {
    if (entry.isDirectory()) continue;
    const file = path.join(entry.parentPath, entry.name);
    const name = path.relative(root, file);
    assert(entry.isFile(), "Unexpected link " + name + "." + advice);
    assert(
      !(fs.statSync(file).mode & 0o111) ||
        /^codex-resources\/voice\/(lib|plugins)\/[\w.-]+\.dylib$/.test(name) ||
        executables.includes(name),
      "Unexpected executable " + name + "." + advice,
    );
  }
}
export function managedTest(smoke, singleUpdate = false, legacy = false) {
  const packages = singleUpdate ? ["A", "B"] : ["A", "B", "C"];
  const sources = (smoke ? ["A"] : packages).map((suffix) => {
    const name = "CODEX_BUILD_" + suffix;
    assert(process.env[name], "Set " + name + " to the package directory");
    return fs.realpathSync(process.env[name]);
  });
  const root = import.meta.dirname;
  process.umask(0o077);
  const scratch = "/Volumes/Scratch/tmp";
  const directory =
    process.env.CODEX_TEST_TMPDIR ??
    (fs.existsSync(scratch) ? scratch : os.tmpdir());
  const home = fs.mkdtempSync(path.join(fs.realpathSync(directory), "t-"));
  const cwd = path.join(home, "work");
  const codex = path.join(home, ".codex");
  const pkg = path.join(codex, "packages/agoodkind");
  const daemon = path.join(codex, "app-server-daemon");
  const socket = path.join(codex, "app-server-control/app-server-control.sock");
  const current = path.join(pkg, "current");
  const cli = path.join(current, "bin/codex");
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
    CODEX_APP_SERVER_MANAGED_CONFIG_PATH: path.join(
      codex,
      "managed_config.toml",
    ),
    HTTP_PROXY: "http://127.0.0.1:9",
    HTTPS_PROXY: "http://127.0.0.1:9",
    NO_PROXY: "127.0.0.1,localhost",
    RUST_MIN_STACK: "16777216",
  };
  for (const dir of [cwd, env.TMPDIR, pkg, daemon, path.dirname(socket)])
    fs.mkdirSync(dir, { recursive: true });
  const opts = { cwd, env, encoding: "utf8", timeout: 360000 };
  const write = (file, data) => fs.writeFileSync(file, JSON.stringify(data));
  const read = (file) => JSON.parse(fs.readFileSync(file, "utf8"));
  const pid = () => read(path.join(daemon, "daemon.pid")).pid;
  const elapsed = () => new Date().toISOString();
  const trace = (event, detail = {}) =>
    console.log(JSON.stringify({ at: elapsed(), event, ...detail }));

  const observe = path.join(home, "observe");
  const builds = [];
  function prepare() {
    execFileSync(
      "clang",
      ["-Wall", "-Werror", path.join(root, "observe.c"), "-o", observe],
      opts,
    );
    for (const source of sources) {
      checkPackage(source);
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
    // Seed the old layout once. The installer owns every subsequent selection.
    fs.symlinkSync(path.relative(pkg, builds[0].dir), current);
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
  function legacySelection() {
    return legacy && fs.lstatSync(current).isSymbolicLink();
  }
  function cliPath(build) {
    return legacySelection() ? build.bin : cli;
  }
  function inspectDaemon() {
    const server = inspect(pid());
    assert.equal(server.bin, legacySelection() ? fs.realpathSync(managed) : cli);
    return server;
  }
  async function verifyInstallation(build) {
    const server = inspectDaemon();
    if (!legacySelection()) {
      assert(
        fs.lstatSync(current).isDirectory(),
        "Expected a real CLI directory",
      );
      assert.equal(fs.realpathSync(cli), cli);
      const installed = fs.statSync(cli, { bigint: true });
      const selected = fs.statSync(managed, { bigint: true });
      assert.equal(installed.dev, selected.dev);
      assert.equal(
        installed.ino,
        selected.ino,
        "CLI and daemon must share one file",
      );
    }
    execFileSync("/usr/bin/cmp", ["-s", build.bin, server.bin], opts);
    const status = await daemonRun({ bin: server.bin }, "version");
    assert.equal(status.status, "running");
    assert.equal(status.managedCodexVersion, build.ver);
    if (!legacySelection()) {
      assert.equal(status.cliVersion, build.ver);
      assert.equal(status.appServerVersion, build.ver);
    }
    assert(!status.handoff);
    trace("verified installation", { server, version: build.ver });
    return server;
  }
  const events = new EventEmitter();
  const signal = () => events.emit("change");
  let failure,
    done = false;
  function fail(err) {
    if (!done && !failure) {
      failure = err;
      signal();
    }
  }
  async function until(label, predicate, timeout = 360000) {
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
    return identity(
      execFileSync(observe, ["process", String(pid)], opts).trim(),
    );
  }
  async function watchProcess(previous, event) {
    const proc = spawn(observe, [event, String(previous.pid)], {
      cwd,
      env,
      stdio: ["ignore", "pipe", "inherit"],
    });
    watchers.add(proc);
    let observedAt;
    proc.on("error", fail);
    proc.on("close", (code) => {
      watchers.delete(proc);
      if (code !== 0) fail(Error("Cannot observe PID " + previous.pid));
      else {
        if (!Number.isSafeInteger(observedAt)) {
          fail(Error("Missing process event timestamp"));
          return;
        }
        trace(event, { ...previous, observedAt });
        signal();
      }
    });
    const lines = createInterface({ input: proc.stdout });
    let armed;
    lines.on("line", (line) => {
      if (armed) observedAt = Number(line);
      else armed = line;
      signal();
    });
    await until(event + " notification registration", () => armed);
    assert.deepEqual(identity(armed), previous);
    return () => until(event + " of " + previous.pid, () => observedAt);
  }
  async function verifyCut(previous, exited, next) {
    const exitMs = await exited();
    const result = read(path.join(daemon, "daemon.handoff.last.json"));
    const replacement = await verifyInstallation(next);
    assert.equal(result.sourcePid, previous.pid);
    assert.equal(result.successorPid, replacement.pid);
    assert.equal(result.outcome, "completed");
    assert.notEqual(previous.pid, replacement.pid);
    assert(
      Number.isSafeInteger(result.cutoverStartedMs),
      "Missing verified cutover time",
    );
    const elapsedMs = exitMs - result.cutoverStartedMs;
    trace("daemon promoted", {
      previous,
      replacement,
      version: next.ver,
      elapsedMs,
      result,
    });
    assert(
      elapsedMs >= 0 && elapsedMs <= 5000,
      "Source exit took " + elapsedMs + "ms",
    );
  }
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
  async function daemonRun(build, action, ...args) {
    const { stdout } = await runFile(
      build.bin,
      ["app-server", "daemon", action, ...args],
      { ...opts, timeout: 600000 },
    );
    const status = JSON.parse(stdout);
    const executable = status.managedCodexPath;
    if (executable) assert(executable.startsWith(codex + "/"));
    return status;
  }

  function stopWatching() {
    done = true;
    for (const watcher of watchers) watcher.kill();
  }
  return {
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
    prepare,
    signal,
    fail,
    until,
    identity,
    inspect,
    watchProcess,
    connect,
    verifyCut,
    daemonRun,
    stopWatching,
    get failure() {
      return failure;
    },
  };
}
