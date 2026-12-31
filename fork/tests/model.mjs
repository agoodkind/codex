import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import { zstdDecompressSync } from "node:zlib";

export const question = "Choose the destination";
export const answer = "Custom destination";

export function createModel({
  names,
  runDocker,
  signal,
  fail,
  trace,
  approvals,
  smoke,
  recovery,
}) {
  const sessions = [];
  const counts = new Map();
  let answerAllowed = false;
  const holding = new Set();
  let generation;
  let verified;
  const disconnected = new Set();

  function lastOutput(input, callId) {
    const outputs = input.filter(
      (item) => item.type === "function_call_output" && item.call_id === callId,
    );
    assert.equal(
      outputs.length,
      1,
      "Missing or repeated outcome for " + callId,
    );
    return JSON.stringify(outputs[0].output);
  }

  function commandStep(prompt, index, input, call, reply, send, res) {
    const marker = "receipt-" + generation;
    const name = names[generation - 1];
    if (index === 0 || index === 2) {
      if (index === 2) {
        const output = lastOutput(input, "resp-" + prompt + "-1");
        assert(output.includes("received " + marker));
      }
      call("exec_command", {
        cmd:
          index === 0
            ? "exec /bin/bash ./echo.sh"
            : "bash container.sh " + name + " 64m",
        tty: true,
        login: false,
        yield_time_ms: 500,
      });
      return;
    }
    const output = lastOutput(input, "resp-" + prompt + "-" + (index - 1));
    const session = Number(
      output.match(/Process running with session ID (\d+)/)?.[1],
    );
    assert(session, "Missing terminal ID for " + prompt);
    if (index === 1 || index === 3) {
      sessions.push(String(session));
      call("write_stdin", {
        session_id: session,
        chars: marker + "\n",
        yield_time_ms: 500,
      });
      return;
    }
    assert.equal(index, 4, "Unexpected command replay");
    assert.equal(String(session), sessions[1]);
    assert(output.includes(marker));
    assert.deepEqual(runDocker("logs", name).trim().split(/\s+/), [marker]);
    if (smoke) {
      reply();
      return;
    }
    holdResponse(prompt, marker, send, res);
  }

  function holdResponse(prompt, marker, send, res) {
    const id = "partial-" + prompt;
    send({
      type: "response.output_item.added",
      output_index: 0,
      item: {
        id,
        role: "assistant",
        type: "message",
        content: [],
      },
    });
    send({
      type: "response.output_text.delta",
      item_id: id,
      output_index: 0,
      content_index: 0,
      delta: "Waiting for " + marker + " ",
    });
    holding.add(prompt);
    res.on("close", () => {
      disconnected.add(prompt);
      trace("original response closed", { prompt });
      signal();
    });
    signal();
  }

  const model = http.createServer(async (req, res) => {
    try {
      if (req.method !== "POST" || !req.url.endsWith("/responses")) {
        res.writeHead(404);
        res.end();
        return;
      }
      const body = [];
      for await (const chunk of req) body.push(chunk);
      const bytes = Buffer.concat(body);
      const payload = JSON.parse(
        req.headers["content-encoding"] === "zstd"
          ? zstdDecompressSync(bytes)
          : bytes,
      );
      const lastUser = payload.input.filter((x) => x.role === "user").at(-1);
      const title =
        /^(?:Generate a (?:concise, single-line task|short kebab-case) title|Write a title)/.test(
          lastUser?.content?.[0]?.text,
        );
      const delivery = payload.input.findLast(
        (item) =>
          item.type === "function_call_output" &&
          JSON.stringify(item.output).includes("<input>probe-received-"),
      );
      const latest = JSON.stringify(delivery ?? lastUser);
      const prompt = title
        ? "title"
        : recovery
          ? recovery.prompt(payload.input)
          : (latest?.match(
              /probe-(?:cut-[12]|store|read-[012]|side-[a-z0-9]+|question|plan|command|permission|parent|pause|(?:active|mention|message|received|target)-[a-z0-9]+)/i,
            )?.[0] ??
            (latest?.includes("Continue the unfinished work")
              ? [...holding].find((prompt) =>
                  JSON.stringify(payload.input).includes(prompt),
                )
              : undefined));
      assert(prompt, "Unexpected model request");
      const index = counts.get(prompt) ?? 0;
      counts.set(prompt, index + 1);
      const id = "resp-" + prompt + "-" + index;
      trace("response request", { prompt, index });
      res.writeHead(200, {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
      });
      const send = (data) =>
        res.write(
          "event: " + data.type + "\ndata: " + JSON.stringify(data) + "\n\n",
        );
      send({ type: "response.created", response: { id } });
      const call = (name, args, namespace) =>
        send({
          type: "response.output_item.done",
          item: {
            type: "function_call",
            name,
            namespace,
            call_id: id,
            arguments: JSON.stringify(args),
          },
        });
      const reply = (text = "reply-" + prompt) =>
        send({
          type: "response.output_item.done",
          item: {
            id: "msg-" + id,
            role: "assistant",
            type: "message",
            content: [{ type: "output_text", text }],
          },
        });
      const paused =
        prompt === "probe-pause" || prompt.startsWith("probe-active-");
      const mention = prompt.startsWith("probe-mention-");
      const daemonChatNamespace = payload.tools.find(
        (tool) => tool.name === "mcp__codex_threads",
      );
      const tuiNamespace = payload.tools.find(
        (tool) => tool.name === "mcp__codex_tui",
      );
      const chatNamespace = daemonChatNamespace ?? tuiNamespace;
      if (paused || mention || prompt.startsWith("probe-message-")) {
        for (const name of ["read_thread", "send_message_to_thread"])
          assert(
            chatNamespace?.tools.some((tool) => tool.name === name),
            prompt + " request " + index + " did not advertise " + name,
          );
        if (daemonChatNamespace && tuiNamespace) {
          for (const name of ["read_thread", "send_message_to_thread"])
            assert(
              !tuiNamespace.tools.some((tool) => tool.name === name),
              "codex_tui duplicated daemon chat tool " + name,
            );
        }
      }
      if (title) reply(JSON.stringify({ title: "test-daemon-updates" }));
      else if (recovery && prompt !== "probe-store") {
        if (await recovery.respond(prompt, index, payload.input, call, reply))
          return holdResponse(prompt, "update", send, res);
      } else if (!smoke && prompt === "probe-received-before") {
        if (index === 0) {
          call("exec_command", {
            cmd: "exec /bin/bash ./echo.sh",
            tty: true,
            login: false,
            yield_time_ms: 500,
          });
        } else if (index === 1) {
          const result = lastOutput(payload.input, "resp-" + prompt + "-0");
          assert.match(result, /Process running with session ID/);
          return holdResponse(prompt, "the command", send, res);
        } else {
          assert.equal(index, 2, "Repeated recipient recovery");
          assert(
            JSON.stringify(payload.input).includes("Continue the unfinished work"),
          );
          reply("The command stopped during the update. I did not run it again.");
        }
      } else if (
        prompt === "probe-parent" ||
        prompt.startsWith("probe-target-") ||
        delivery
      ) {
        assert.equal(index, 0, "Repeated message delivery");
        reply();
      } else if (prompt === "probe-pause" && index === 2) {
        const output = lastOutput(payload.input, "resp-probe-pause-1");
        assert(!output.includes("failed:"), output);
        reply();
      } else if (paused) {
        if (!index) return holdResponse(prompt, prompt, send, res);
        assert.equal(index, 1, "Repeated chat recovery");
        assert(
          JSON.stringify(payload.input).includes(
            "Continue the unfinished work",
          ),
          "The chat did not use forced recovery",
        );
        signal();
        const parent = await verified.promise;
        if (prompt === "probe-pause") {
          assert(parent, "Missing parent for the recovered side chat");
          call(
            "send_message_to_thread",
            { threadId: parent, prompt: "probe-received-recovery" },
            chatNamespace.name,
          );
        } else {
          reply();
        }
      } else if (mention || prompt.startsWith("probe-message-")) {
        assert.equal(
          JSON.stringify(payload.input).includes("<side_conversation>"),
          !mention,
        );
        const threadId = latest.match(/thread:\/\/([a-f0-9-]+)/)?.[1];
        assert(threadId, "Missing destination ID");
        if (index === 0) {
          call("read_thread", { threadId }, chatNamespace.name);
        } else {
          const output = lastOutput(
            payload.input,
            "resp-" + prompt + "-" + (index - 1),
          );
          assert(
            output.includes(threadId) && !output.includes("failed:"),
            output,
          );
          if (mention) {
            assert.equal(index, 1, "Repeated chat read");
            assert(output.includes("reply-probe-target-engine"), output);
            reply();
          } else if (index === 1) {
            assert(
              output.includes("reply-" + prompt.replace("message", "target")),
              output,
            );
            call(
              "send_message_to_thread",
              {
                threadId,
                prompt: prompt.replace("message", "received"),
              },
              chatNamespace.name,
            );
          } else {
            assert.equal(index, 2, "Repeated message request");
            reply();
          }
        }
      } else if (prompt === "probe-command" || prompt === "probe-permission") {
        assert(approvals, "Unexpected approval request outside --decisions");
        approvals.model(prompt, index, payload.input, call, reply);
      } else if (prompt === "probe-store" || prompt.startsWith("probe-read-")) {
        const writing = prompt === "probe-store";
        if (!index) {
          const script = new URL(
            writing ? "store.js" : "read.js",
            import.meta.url,
          );
          send({
            type: "response.output_item.done",
            item: {
              type: "custom_tool_call",
              name: "exec",
              input: fs.readFileSync(script, "utf8"),
              id: "ctc-" + id,
              call_id: id,
            },
          });
        } else {
          assert.equal(index, 1, "Repeated Code Mode operation");
          const output = payload.input.find(
            (item) =>
              item.type === "custom_tool_call_output" &&
              item.call_id === "resp-" + prompt + "-0",
          );
          const expected = writing
            ? "stored destination"
            : JSON.stringify({ city: "Montréal", options: [true, 17, null] });
          assert(
            output?.output.some((part) => part.text === expected),
            "Missing committed Code Mode value for " +
              prompt +
              ": " +
              JSON.stringify(output?.output),
          );
          trace("Code Mode", { prompt, expected });
          reply();
        }
      } else if (prompt.startsWith("probe-cut-")) {
        assert.equal(prompt, "probe-cut-" + generation);
        if (index < 5) {
          commandStep(prompt, index, payload.input, call, reply, send, res);
          if (holding.has(prompt)) return;
        } else if (index === 5) {
          // A replay of the interrupted request must never stand in for a recovery turn.
          const context = JSON.stringify(
            payload.input.findLast((item) =>
              JSON.stringify(item).includes("Continue the unfinished work"),
            ),
          );
          assert(context, "Missing the recovery instruction");
          assert(
            context.includes(
              "Verify the current state of each interrupted operation",
            ),
          );
          assert(context.includes("Never replay raw tool requests."));
          assert(context.includes("ask the user first"));
          for (const number of [0, 1, 2, 3]) {
            assert(
              context.includes("resp-" + prompt + "-" + number),
              "Missing previous call ID",
            );
          }
          signal();
          await verified.promise;
          call("exec_command", { cmd: "cat received", login: false });
          trace("recovery requested receipt", { prompt });
        } else {
          assert.equal(index, 6, "Repeated recovery");
          const output = lastOutput(payload.input, "resp-" + prompt + "-5");
          assert(output.includes("Process exited with code 0"));
          assert.equal(
            output.split("received receipt-" + generation).length,
            2,
          );
          trace("recovery verified receipt", { prompt });
          reply();
        }
      } else if (prompt === "probe-plan") {
        assert.equal(index, 0, "The update submitted a plan decision");
        reply("<proposed_plan>\nKeep both drafts.\n</proposed_plan>");
      } else if (prompt === "probe-question") {
        if (!index)
          call("request_user_input", {
            questions: [
              {
                id: "city",
                header: "City",
                question,
                options: [
                  { label: "Boston", description: "Massachusetts" },
                  { label: "Dallas", description: "Texas" },
                ],
              },
            ],
          });
        else {
          assert(answerAllowed, "The terminal submitted the unfinished form");
          assert.equal(index, 1, "Repeated question response");
          assert(
            JSON.stringify(
              payload.input.filter((x) => x.type === "function_call_output"),
            ).includes(answer),
            "Missing typed answer",
          );
          reply();
        }
      } else {
        assert.equal(index, 0, "Replayed a side conversation");
        if (prompt.startsWith("probe-side-pty"))
          assert(JSON.stringify(payload.input).includes("<side_conversation>"));
        else
          assert(
            JSON.stringify(payload.input).includes("side-marker-" + prompt),
            "Missing injected side chat context",
          );
        reply();
      }
      send({
        type: "response.completed",
        response: {
          id,
          usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 },
        },
      });
      res.end();
      signal();
    } catch (err) {
      res.destroy();
      fail(err);
    }
  });

  return {
    model,
    sessions,
    counts,
    begin(index) {
      generation = index;
      verified = Promise.withResolvers();
      holding.clear();
      sessions.length = 0;
    },
    confirmInterruption: (parent) => verified.resolve(parent),
    pending: (prompt) => holding.has(prompt) && !disconnected.has(prompt),
    disconnected: (prompt) => disconnected.has(prompt),
    submitAnswer() {
      answerAllowed = true;
    },
  };
}
