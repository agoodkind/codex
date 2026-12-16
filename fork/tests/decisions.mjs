import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

export function pendingApprovals({ cwd, root, until, trace, fail }) {
  const effect = path.join(cwd, "effect");
  const allowed = path.join(cwd, "allowed");
  const unrequested = path.join(cwd, "unrequested");
  const command = {
    prompt: "probe-command",
    method: "item/commandExecution/requestApproval",
    tool: "exec_command",
    args: {
      cmd: "bash approval-effect.sh",
      login: false,
      tty: false,
      sandbox_permissions: "require_escalated",
      justification: "Record one test launch outside the read-only workspace.",
    },
    result: { decision: "accept" },
  };
  const permission = {
    prompt: "probe-permission",
    method: "item/permissions/requestApproval",
    tool: "request_permissions",
    args: { permissions: { file_system: { write: ["allowed"] } } },
    result: {
      permissions: { fileSystem: { write: [allowed, unrequested] } },
      scope: "turn",
    },
  };
  const reviews = [command, permission];

  function model(prompt, index, input, call, reply) {
    const review = reviews.find((entry) => entry.prompt === prompt);
    assert(review, "Unexpected approval prompt");
    if (index === 0) {
      call(review.tool, review.args);
      return;
    }
    assert(review.answered, "The model continued before approval");
    assert.equal(index, 1, "Repeated approval result");
    const results = input.filter(
      (item) =>
        item.type === "function_call_output" &&
        item.call_id === review.request.params.itemId,
    );
    assert.equal(
      results.length,
      1,
      "Expected one output for the original tool call",
    );
    const output = JSON.stringify(results[0].output);
    if (review === command)
      assert(
        output.includes("Process exited with code 0"),
        "The command failed",
      );
    else {
      assert(output.includes(allowed), "The grant omitted the requested path");
      assert(
        !output.includes(unrequested),
        "The grant included an unrequested path",
      );
    }
    reply();
  }

  function listen(observer) {
    observer.ws.on("message", (raw) => {
      const message = JSON.parse(raw);
      for (const review of reviews) {
        if (review.answered) continue;
        if (
          message.method === review.method &&
          message.params.threadId === review.threadId
        ) {
          if (review.current)
            fail(Error("Duplicate pending request for " + review.prompt));
          review.current = message;
        }
        if (
          review.request &&
          message.method === "serverRequest/resolved" &&
          message.params.requestId === review.request.id
        ) {
          fail(
            Error("The server resolved " + review.prompt + " before approval"),
          );
        }
        if (
          message.method === "turn/completed" &&
          message.params.turn.id === review.turnId
        ) {
          fail(
            Error("The turn completed before approval for " + review.prompt),
          );
        }
      }
    });
  }

  async function start(observer) {
    fs.copyFileSync(
      path.resolve(
        root,
        "../../codex-rs/app-server/tests/suite/v2/approval-effect.sh",
      ),
      path.join(cwd, "approval-effect.sh"),
    );
    listen(observer);
    for (const review of reviews) {
      const { thread } = await observer.rpc("thread/start", {
        cwd,
        approvalPolicy: "on-request",
        sandbox: "read-only",
        config: { "features.request_permissions_tool": true },
      });
      review.threadId = thread.id;
      review.turnId = await observer.start(thread.id, review.prompt);
      review.request = await until(review.method, () => review.current);
      assert.equal(review.request.params.turnId, review.turnId);
      assert.equal(
        review.request.params.itemId,
        "resp-" + review.prompt + "-0",
      );
    }
    assert.notEqual(command.threadId, permission.threadId);
    assert.notEqual(command.request.id, permission.request.id);
    assert(command.request.params.command.includes(command.args.cmd));
    assert.deepEqual(permission.request.params.permissions.fileSystem.write, [
      allowed,
    ]);
  }

  async function resume(observer) {
    listen(observer);
    for (const review of reviews) {
      review.current = undefined;
      await observer.rpc("thread/resume", { threadId: review.threadId });
      await until("replayed " + review.method, () => review.current);
      assert.deepEqual(review.current, review.request);
    }
  }

  async function check(observer, counts, phase) {
    assert(!fs.existsSync(effect), "The command ran before approval");
    for (const review of reviews) {
      assert.equal(counts.get(review.prompt), 1);
      const turn = (await observer.turns(review.threadId)).at(-1);
      assert.equal(turn.id, review.turnId);
      assert.equal(turn.status, "inProgress");
      trace("approval pending", {
        phase,
        tool: review.tool,
        thread: review.threadId,
        turn: review.turnId,
        call: review.request.params.itemId,
      });
    }
  }

  async function answer(observer, counts) {
    for (const review of reviews) {
      review.answered = true;
      observer.ws.send(
        JSON.stringify({ id: review.request.id, result: review.result }),
      );
      await observer.finish(review.turnId);
      assert.equal(counts.get(review.prompt), 2);
      const turn = (await observer.turns(review.threadId)).at(-1);
      assert.equal(turn.id, review.turnId);
      assert.deepEqual(
        turn.items
          .filter((item) => item.type === "agentMessage")
          .map((item) => item.text),
        ["reply-" + review.prompt],
      );
      trace("approval completed", { tool: review.tool, turn: review.turnId });
    }
  }

  function verifyLaunch() {
    const launches = fs.readFileSync(effect, "utf8").trim().split("\n");
    assert.equal(launches.length, 1, "Expected one command launch");
    assert.match(launches[0], /^\d+$/);
    trace("approved command launched", {
      pid: Number(launches[0]),
      launches: launches.length,
    });
  }
  return { start, resume, model, check, answer, verifyLaunch };
}
