// [ag] Reproduce a forced update while two saved chats wait for command output.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import fs from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";
import WebSocket from "ws";
import { managedTest } from "./managed.mjs";
import { createModel } from "./model.mjs";

const { values } = parseArgs({
  options: {
    "snapshot-timeouts": { type: "string" },
    "baseline": { type: "boolean" },
    "releases": { type: "boolean" },
  },
});
const forced = values["snapshot-timeouts"] !== undefined;
if (forced) assert.equal(values["snapshot-timeouts"], "3");
const { baseline, releases } = values;
assert(
  !baseline || !releases || forced,
  "Use --baseline to check failed recovery after three timeouts",
);
const expectFailure = baseline && forced;
const executable = process.env.CODEX_TEST_APP_SERVER;
if (!releases)
  assert(
    executable && path.isAbsolute(executable),
    "Set CODEX_TEST_APP_SERVER to the absolute path of a debug codex-app-server build",
  );
const runtime = managedTest(!releases, true);
const { root, codex, cwd, socket, home, env, trace, signal, fail, until } =
  runtime;
const successor = path.join(path.dirname(socket), "successor.sock");
let appServer;
const chats = new Map();
const children = new Set();
const waiting = new Set();
const recovering = new Set();
const release = Promise.withResolvers();
const hidden =
  "The server restarted and interrupted the previous turn. Continue the unfinished work from the saved conversation. Check the current state before repeating actions that may already have completed.";

const recovery = {
  prompt(input) {
    for (const item of input) {
      if (item.type === "agent_message") {
        const child = JSON.stringify(item).match(/probe-child-\d+/)?.[0];
        if (child) return child;
      }
      if (item.type !== "message" || item.role !== "user") continue;
      for (const part of item.content) {
        const prompt = part.text?.match(
          /probe-(?:(chat|child|parent)-\d+|store)/,
        )?.[0];
        if (prompt) return prompt;
      }
    }
    throw Error(
      "Missing probe in " + JSON.stringify(input.map((item) => item.type)),
    );
  },
  async respond(prompt, index, input, call, reply) {
    if (prompt.startsWith("probe-child-")) {
      assert.equal(index, 0);
      children.add(prompt);
      reply();
    } else if (prompt.startsWith("probe-parent-") && index < 2) {
      const id = Number(prompt.at(-1)) * 2 + index;
      call(
        "spawn_agent",
        {
          task_name: "child" + id,
          message: "probe-child-" + id,
          fork_turns: "none",
        },
        "collaboration",
      );
    } else if (!prompt.startsWith("probe-chat-")) {
      assert.equal(index, 2);
      reply();
    } else if (index === 0) {
      call("exec_command", {
        cmd: "bash echo.sh",
        tty: true,
        login: false,
        yield_time_ms: 500,
      });
    } else if (index === 1 || index === 2) {
      const previous = input.find(
        (item) =>
          item.type === "function_call_output" &&
          item.call_id === "resp-" + prompt + "-" + (index - 1),
      );
      const output = JSON.stringify(previous?.output);
      const session = Number(
        output?.match(/Process running with session ID (\d+)/)?.[1],
      );
      assert(session, "Expected a running terminal for " + prompt);
      if (index === 2) {
        assert(output.includes("received " + prompt));
        waiting.add(prompt);
      }
      call("write_stdin", {
        session_id: session,
        chars: index === 1 ? prompt + "\n" : "",
        yield_time_ms: index === 1 ? 500 : 300000,
      });
    } else {
      const context = JSON.stringify(input);
      const instruction = forced ? hidden : "Continue the unfinished work";
      if (!context.includes(instruction)) {
        assert.equal(index, 3, "Unexpected model request before recovery");
        return true;
      }
      assert(
        !recovering.has(prompt),
        "Repeated automatic continuation for " + prompt,
      );
      assert.equal(context.split(instruction).length, 2);
      recovering.add(prompt);
      signal();
      await release.promise;
      reply("resumed " + prompt);
    }
  },
};
const { model } = createModel({ recovery, trace, signal, fail });
let timeouts = 0;
const logFile = path.join(runtime.daemon, "daemon.stderr.log");
const timeoutCount = (log) =>
  log.match(/The daemon recovery snapshot timed out/g)?.length ?? 0;
const servers = new Set();
const clients = [];
const controls = [];
let activeBuild;

async function launch(address, standby) {
  const watcher = fs.watch(path.dirname(address), signal);
  const log = fs.openSync(logFile, "a");
  try {
    const child = spawn(
      appServer,
      ["--listen", "unix://" + address, "--managed-daemon"],
      {
        cwd,
        stdio: ["ignore", "ignore", log],
        env: {
          ...env,
          RUST_LOG: "error,codex_app_server::handoff=info",
          CODEX_DAEMON_SHUTDOWN_SOCKET: address,
          ...(standby ? { CODEX_HANDOFF_SUCCESSOR: "1" } : {}),
        },
      },
    );
    child.on("error", fail);
    child.on("exit", () => {
      if (servers.delete(child)) fail(Error("Unexpected daemon exit"));
    });
    servers.add(child);
    await until("daemon socket", () => fs.existsSync(address), 30000);
    return child;
  } finally {
    fs.closeSync(log);
    watcher.close();
  }
}

async function control(address, command) {
  const ws = new WebSocket("ws+unix://" + address + ":/daemon/shutdown");
  controls.push(ws);
  const deadline = AbortSignal.timeout(10000);
  await once(ws, "open", { signal: deadline });
  ws.send(command);
  const [reply] = await once(ws, "message", { signal: deadline });
  return reply.toString();
}

async function stop(child) {
  if (!servers.delete(child)) return;
  const exit = once(child, "exit");
  child.kill("SIGKILL");
  await exit;
}

async function replace(source) {
  const next = await launch(successor, true);
  const version = await control(successor, "transfer:version");
  const update = source.pid + "-" + next.pid;
  assert.equal(
    await control(socket, "handoff:" + source.pid + ":" + version),
    "routing",
  );
  const watcher = fs.watch(logFile, signal);
  try {
    await until(
      "checkpoint attempts",
      () => {
        const log = fs.readFileSync(logFile, "utf8");
        return forced
          ? timeoutCount(log) >= 3
          : log.includes('"stage":"preparing"');
      },
      15000,
    );
  } catch (error) {
    console.error(
      fs
        .readFileSync(logFile, "utf8")
        .split("\n")
        .filter((line) => /snapshot|timed out|transfer|handoff|WARN/.test(line))
        .slice(-15),
    );
    throw error;
  } finally {
    watcher.close();
  }
  if (!baseline)
    assert.equal(
      await control(socket, "transfer:protect:" + update),
      "protected",
    );
  assert.equal(await control(socket, "transfer:retire:" + update), "retired");
  await stop(source);
  timeouts = timeoutCount(fs.readFileSync(logFile, "utf8"));
  const [transferred, interrupted] = JSON.parse(
    await control(successor, "transfer:counts"),
  );
  trace("forced retirement", { transferred, interrupted, timeouts });
  if (expectFailure) assert.equal(interrupted, null);
  if (forced && !baseline) assert.equal(interrupted, chats.size);
  assert.equal(await control(successor, "promote:" + next.pid), "promoted");
  assert.equal(timeouts, forced ? 3 : 0);
}

async function openWork(client) {
  await Promise.all(
    Array.from({ length: 7 }, async (_, i) => {
      const store = i === 4;
      const prompt =
        i < 4 ? "probe-parent-" + i : store ? "probe-store" : "probe-chat-" + i;
      const dir = path.join(cwd, "work-" + i);
      fs.mkdirSync(dir);
      fs.copyFileSync(path.join(root, "echo.sh"), path.join(dir, "echo.sh"));
      const { thread } = await client.rpc("thread/start", {
        cwd: dir,
        config: { "features.code_mode": store },
      });
      const original = await client.start(thread.id, prompt);
      if (i < 5) await client.finish(original);
      else chats.set(prompt, { id: thread.id, original, dir });
    }),
  );
  await until(
    "two waiting chats and eight subagents",
    () => children.size === 8 && waiting.size === 2,
    30000,
  );
  const { data } = await client.rpc("thread/loaded/list", {});
  trace("before update", {
    loaded: data.length,
    children: children.size,
    waiting: waiting.size,
  });
  assert.equal(data.length, 15);
  for (const { id } of chats.values()) {
    const { data } = await client.rpc("thread/backgroundTerminals/list", {
      threadId: id,
    });
    assert.equal(data.length, 1);
  }
}

function checkReceipts(prompt, dir) {
  const lines = (file) =>
    fs.readFileSync(path.join(dir, file), "utf8").trim().split("\n");
  assert.equal(lines("launches").length, 1, "Command replay for " + prompt);
  assert.deepEqual(lines("received"), ["received " + prompt]);
}

async function checkRecovery() {
  // Require both requests before starting a client on the new daemon.
  if (!expectFailure)
    await until(
      "both automatic model requests",
      () => recovering.size === 2,
      30000,
    );
  const client = await runtime.connect();
  clients.push(client);
  const continued = new Map();
  for (const [prompt, { id, original, dir }] of chats) {
    await client.rpc("thread/resume", { threadId: id });
    const turns = await client.turns(id);
    checkReceipts(prompt, dir);
    assert.equal(turns[0].id, original);
    assert.equal(turns[0].status, "interrupted");
    assert.equal(turns.length, expectFailure ? 1 : 2);
    if (expectFailure) continue;
    if ((!releases || forced) && !baseline)
      assert.match(
        turns[0].error?.message,
        /^Codex interrupted this turn to update the background server\. Interruption duration: \d+ ms\.$/,
      );
    assert.equal(turns[1].status, "inProgress");
    assert.notEqual(turns[1].id, original);
    continued.set(prompt, turns[1].id);
  }
  release.resolve();
  for (const [prompt, turn] of continued) {
    await client.finish(turn);
    const { id, original, dir } = chats.get(prompt);
    const turns = await client.turns(id);
    assert.equal(turns.length, 2);
    assert.equal(turns[1].id, turn);
    assert.equal(turns[1].status, "completed");
    assert.deepEqual(
      turns[1].items
        .filter((item) => item.type === "agentMessage")
        .map((item) => item.text),
      ["resumed " + prompt],
    );
    assert(!turns[1].items.some((item) => item.type === "userMessage"));
    assert(!JSON.stringify(turns).includes(hidden));
    checkReceipts(prompt, dir);
    trace("automatic continuation completed", {
      prompt,
      id,
      original,
      turn,
      notice: turns[0].error?.message,
    });
  }
  assert.equal(recovering.size, expectFailure ? 0 : 2);
}

// Stop only the Code Mode host that this test started in its private home.
async function blockExport(previous) {
  const rows = execFileSync(
    runtime.observe,
    ["children", String(previous.pid)],
    runtime.opts,
  );
  const hosts = rows
    .trim()
    .split("\n")
    .map(runtime.identity)
    .filter(
      ({ bin }) =>
        bin.startsWith(home + "/") &&
        path.basename(bin) === "codex-code-mode-host",
    );
  assert.equal(hosts.length, 1, "Expected one isolated Code Mode host");
  const host = hosts[0];
  const exited = await runtime.watchProcess(host, "exit");
  assert.deepEqual(runtime.inspect(host.pid), host);
  process.kill(host.pid, "SIGSTOP");
  trace("blocked Code Mode export", { pid: host.pid });
  return async () => {
    try {
      process.kill(host.pid, 0);
      assert.equal(runtime.inspect(host.pid).start, host.start);
      process.kill(host.pid, "SIGCONT");
    } catch (error) {
      if (error.code !== "ESRCH" && !error.stderr?.includes("No such process"))
        throw error;
    }
    await exited();
  };
}

async function run() {
  model.listen(0, "127.0.0.1");
  await once(model, "listening");
  runtime.prepare();
  const config = fs
    .readFileSync(path.join(root, "continuity.toml"), "utf8")
    .replace("PORT", String(model.address().port))
    .replace("WORKDIR", cwd)
    .replace(
      "features.code_mode = false",
      "features.code_mode = false\nfeatures.multi_agent_v2.enabled = true\nfeatures.wake_on_agent_messages = false",
    );
  fs.writeFileSync(path.join(codex, "config.toml"), config);
  let source;
  if (releases) {
    activeBuild = runtime.builds[0];
    await runtime.daemonRun(activeBuild, "start");
    await runtime.verifyInstallation(activeBuild);
  } else {
    // InstallContext discovers the release's Code Mode host next to this copy.
    appServer = path.join(runtime.builds[0].dir, "bin", "codex-app-server");
    fs.copyFileSync(executable, appServer, fs.constants.COPYFILE_FICLONE);
    source = await launch(socket, false);
  }
  const client = await runtime.connect();
  clients.push(client);
  await openWork(client);
  if (releases) {
    const previous = runtime.inspectDaemon();
    const exited = await runtime.watchProcess(previous, "exit");
    activeBuild = runtime.builds[1];
    const unblock = forced ? await blockExport(previous) : undefined;
    try {
      await runtime.daemonRun(activeBuild, "update", "--from-cli", "--yes");
    } finally {
      await unblock?.();
    }
    await runtime.verifyCut(previous, exited, activeBuild);
    timeouts = timeoutCount(fs.readFileSync(logFile, "utf8"));
    assert.equal(timeouts, forced ? 3 : 0);
    if (expectFailure)
      assert.equal(
        runtime.read(path.join(runtime.daemon, "daemon.handoff.last.json"))
          .interrupted,
        null,
      );
  } else {
    const unblock = forced ? await blockExport(source) : undefined;
    try {
      await replace(source);
    } finally {
      await stop(source);
      await unblock?.();
    }
  }
  await checkRecovery();
  if (runtime.failure) throw runtime.failure;
}

try {
  await run();
} finally {
  runtime.stopWatching();
  release.resolve();
  for (const { ws } of clients) ws.terminate();
  for (const ws of controls) ws.terminate();
  await Promise.all([...servers].map(stop));
  if (activeBuild) await runtime.daemonRun(activeBuild, "stop");
  model.closeAllConnections();
  model.close();
  fs.rmSync(home, { recursive: true, maxRetries: 3 });
}
trace(expectFailure ? "ORIGINAL FAILURE REPRODUCED" : "PASS", {
  timeouts,
  recovered: recovering.size,
});
