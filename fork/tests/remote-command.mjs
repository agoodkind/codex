#!/usr/bin/env node
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { createInterface } from "node:readline";
import { zstdDecompressSync } from "node:zlib";
import { managedTest } from "./managed.mjs";

const smoke = process.argv[2] === "--smoke";
assert.equal(process.argv.length, smoke ? 3 : 2, "Use [--smoke]");
const runtime = managedTest(smoke);
const {
  builds,
  env,
  cwd,
  home,
  codex,
  root,
  inspectDaemon,
  verifyInstallation,
  trace,
  fail,
  signal,
  until,
  connect,
  daemonRun,
  inspect,
  watchProcess,
  verifyCut,
} = runtime;
const environments = [{ environmentId: "test-remote", cwd }];
const requests = new Map();
const markers = [];
let session, threadId, observer, server, started;

const model = http.createServer(async (req, res) => {
  try {
    if (req.method !== "POST" || !req.url.endsWith("/responses")) {
      res.writeHead(404).end();
      return;
    }
    const body = [];
    for await (const chunk of req) body.push(chunk);
    const bytes = Buffer.concat(body);
    const { input } = JSON.parse(
      req.headers["content-encoding"] === "zstd"
        ? zstdDecompressSync(bytes)
        : bytes,
    );
    const user = input.filter((item) => item.role === "user").at(-1);
    const prompt = user.content[0].text;
    const title =
      /^Generate a (?:concise, single-line task|short kebab-case) title/.test(
        prompt,
      );
    const id = title ? "title" : prompt;
    if (!title) assert.match(prompt, /^remote-(start-)?[12]$/);
    const index = requests.get(id) ?? 0;
    requests.set(id, index + 1);
    const responseId = "resp-" + id + "-" + index;
    res.writeHead(200, { "Content-Type": "text/event-stream" });
    const send = (event) =>
      res.write(
        "event: " + event.type + "\ndata: " + JSON.stringify(event) + "\n\n",
      );
    send({ type: "response.created", response: { id: responseId } });
    const launch = prompt.startsWith("remote-start-");
    if (!title && index === 0) {
      const args = launch
        ? {
            cmd: "exec /bin/bash ./echo.sh",
            tty: true,
            login: false,
            yield_time_ms: 500,
          }
        : { session_id: session, chars: prompt + "\n", yield_time_ms: 500 };
      send({
        type: "response.output_item.done",
        item: {
          type: "function_call",
          name: launch ? "exec_command" : "write_stdin",
          call_id: responseId,
          arguments: JSON.stringify(args),
        },
      });
    } else {
      if (!title) {
        assert.equal(index, 1, "Repeated model request for " + id);
        const result = input.find(
          (item) =>
            item.type === "function_call_output" &&
            item.call_id === "resp-" + id + "-0",
        );
        assert(result, "Missing tool output for " + id);
        const output =
          typeof result.output === "string"
            ? result.output
            : JSON.stringify(result.output);
        const current = Number(
          output.match(/Process running with session ID (\d+)/)?.[1],
        );
        assert(current, "Missing remote terminal for " + id);
        if (launch) session = current;
        else {
          assert.equal(current, session);
          assert.equal(
            output.split("received " + id).length,
            2,
            "Expected one remote reply for " + id,
          );
          markers.push("received " + id);
        }
      }
      send({
        type: "response.output_item.done",
        item: {
          id: "msg-" + responseId,
          role: "assistant",
          type: "message",
          content: [
            {
              type: "output_text",
              text: title
                ? JSON.stringify({ title: "test-remote-commands" })
                : "done-" + id,
            },
          ],
        },
      });
    }
    send({
      type: "response.completed",
      response: {
        id: responseId,
        usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 },
      },
    });
    res.end();
  } catch (error) {
    res.destroy();
    fail(error);
  }
});

async function startServer() {
  const tokenFile = path.join(home, "exec-server.token");
  fs.writeFileSync(tokenFile, randomBytes(32).toString("hex"));
  server = spawn(
    path.join(builds[0].dir, "bin/codex-exec-server"),
    [
      "--listen",
      "ws://127.0.0.1:0",
      "--ws-auth",
      "capability-token",
      "--ws-token-file",
      tokenFile,
    ],
    { cwd, env, stdio: ["ignore", "pipe", "inherit"] },
  );
  server.on("error", fail);
  server.on("exit", () => fail(Error("exec-server exited")));
  let address;
  createInterface({ input: server.stdout }).once("line", (line) => {
    address = line;
    signal();
  });
  await until("exec-server address", () => address);
  assert.match(address, /^ws:\/\/127\.0\.0\.1:\d+$/);
  const config = fs
    .readFileSync(path.join(root, "remote.toml"), "utf8")
    .replace("WEBSOCKET_URL", address)
    .replace("EXEC_SERVER_TOKEN", fs.readFileSync(tokenFile, "utf8"));
  fs.writeFileSync(path.join(codex, "environments.toml"), config);
  fs.copyFileSync(path.join(root, "echo.sh"), path.join(cwd, "echo.sh"));
  trace("exec-server listening", { pid: server.pid, address });
}

async function turn(prompt) {
  const { turn } = await observer.rpc("turn/start", {
    threadId,
    environments,
    input: [{ type: "text", text: prompt }],
  });
  await observer.finish(turn.id);
  const latest = (await observer.turns(threadId)).at(-1);
  assert.equal(latest.id, turn.id);
  assert.equal(latest.status, "completed");
  assert.deepEqual(
    latest.items
      .filter((item) => item.type === "agentMessage")
      .map((item) => item.text),
    ["done-" + prompt],
  );
  assert.equal(requests.get(prompt), 2);
}

async function check(index) {
  const { data } = await observer.rpc("thread/backgroundTerminals/list", {
    threadId,
  });
  assert.equal(data.length, 1, "Expected one remote background terminal");
  const [entry] = data;
  assert.equal(entry.processId, String(session));
  const launches = fs
    .readFileSync(path.join(cwd, "launches"), "utf8")
    .trim()
    .split("\n");
  assert.equal(launches.length, index, "Repeated remote command");
  const [commandPid, parent] = launches.at(-1).split(" ").map(Number);
  assert.equal(parent, server.pid, "The command must run under exec-server");
  const state = {
    executor: inspect(server.pid),
    command: inspect(commandPid),
    terminal: entry.processId,
    item: entry.itemId,
  };
  const output = fs
    .readFileSync(path.join(cwd, "received"), "utf8")
    .trim()
    .split("\n");
  assert.deepEqual(output, markers);
  trace("remote command", { index, threadId, ...state, output });
  return state;
}

async function update(next) {
  const previous = inspectDaemon();
  const exited = await watchProcess(previous, "exit");
  const updated = await daemonRun(next, "update", "--from-cli", "--yes");
  assert.equal(updated.installedVersion, next.ver);
  observer.ws.terminate();
  await verifyCut(previous, exited, next);
  observer = await connect();
  await observer.rpc("thread/resume", { threadId, environments });
}

async function main() {
  runtime.prepare();
  await startServer();
  model.listen(0, "127.0.0.1");
  await once(model, "listening");
  const config = fs
    .readFileSync(path.join(root, "continuity.toml"), "utf8")
    .replace("PORT", String(model.address().port))
    .replace("WORKDIR", cwd);
  fs.writeFileSync(path.join(codex, "config.toml"), config);
  const status = await daemonRun(builds[0], "start");
  started = true;
  assert.equal(status.managedCodexVersion, builds[0].ver);
  await verifyInstallation(builds[0]);
  observer = await connect();
  threadId = (await observer.rpc("thread/start", { cwd, environments })).thread
    .id;
  const executor = inspect(server.pid);
  for (let index = 1; index <= (smoke ? 1 : builds.length - 1); index++) {
    await turn("remote-start-" + index);
    await turn("remote-" + index);
    const before = await check(index);
    const exited = await watchProcess(before.command, "exit");
    if (smoke) {
      const result = await observer.rpc(
        "thread/backgroundTerminals/terminate",
        {
          threadId,
          processId: String(session),
        },
      );
      assert.equal(result.terminated, true);
    } else {
      await update(builds[index]);
    }
    await exited();
    assert.deepEqual(inspect(server.pid), executor);
    const listed = await observer.rpc("thread/backgroundTerminals/list", {
      threadId,
    });
    assert.deepEqual(
      listed.data,
      [],
      "An interrupted terminal is still available",
    );
    const received = fs
      .readFileSync(path.join(cwd, "received"), "utf8")
      .trim()
      .split("\n");
    assert.deepEqual(received, markers);
    assert.equal(
      fs.readFileSync(path.join(cwd, "launches"), "utf8").trim().split("\n")
        .length,
      index,
    );
    trace("remote command interrupted", { index, threadId, session, markers });
  }
  if (runtime.failure) throw runtime.failure;
}

for (const event of ["SIGINT", "SIGTERM"])
  process.on(event, () => fail(Error(event)));
try {
  await main();
} finally {
  runtime.stopWatching();
  observer?.ws.terminate();
  model.close();
  model.closeAllConnections();
  try {
    if (started) await daemonRun(builds[0], "stop");
  } finally {
    if (server?.pid && server.exitCode === null && server.signalCode === null) {
      const stopped = once(server, "exit");
      server.kill();
      await stopped;
    }
    fs.rmSync(home, { recursive: true, force: true });
  }
}
trace(smoke ? "SMOKE PASS" : "PASS", { updates: builds.length - 1, markers });
