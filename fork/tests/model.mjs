import assert from "node:assert/strict";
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
}) {
  const sessions = [];
  const counts = new Map();
  const release = Promise.withResolvers();
  let response,
    sendDelta,
    answerAllowed = false;
  const parts = [];
  const commands = names.map(
    (name, index) =>
      "bash container.sh " + name + " " + (index ? "64m" : "192m"),
  );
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
      const title = lastUser?.content?.[0]?.text?.startsWith(
        "Generate a concise, single-line task title",
      );
      const prompt = title
        ? "title"
        : JSON.stringify(lastUser)?.match(
            /probe-(?:start|send-[0-2]|side-[a-z0-9]+|hold|question|command|permission)/i,
          )?.[0];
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
      const call = (name, args) =>
        send({
          type: "response.output_item.done",
          item: {
            type: "function_call",
            name,
            call_id: id,
            arguments: JSON.stringify(args),
          },
        });
      const reply = () =>
        send({
          type: "response.output_item.done",
          item: {
            id: "msg-" + id,
            role: "assistant",
            type: "message",
            content: [{ type: "output_text", text: "reply-" + prompt }],
          },
        });
      if (title) reply();
      else if (prompt === "probe-command" || prompt === "probe-permission") {
        assert(approvals, "Unexpected approval request outside --decisions");
        approvals.model(prompt, index, payload.input, call, reply);
      } else if (prompt === "probe-start" || prompt.startsWith("probe-send-")) {
        assert(index < 3, "Repeated model request");
        if (index) {
          const last = payload.input
            .filter((x) => x.type === "function_call_output")
            .at(-1);
          const output =
            typeof last?.output === "string"
              ? last.output
              : JSON.stringify(last?.output);
          const session = Number(
            output?.match(/Process running with session ID (\d+)/)?.[1],
          );
          assert(session, "Docker did not return an active terminal ID");
          if (prompt === "probe-start") sessions.push(session);
          else {
            assert.equal(session, sessions[index - 1]);
            const marker = prompt + "-" + (index - 1);
            assert(output.includes(marker), "Model did not receive " + marker);
            assert.equal(
              runDocker("logs", names[index - 1])
                .split(/\s+/)
                .filter((s) => s === marker).length,
              1,
            );
            trace("docker echo", { marker, session });
          }
        }
        if (index === 2) reply();
        else if (prompt === "probe-start") {
          call("exec_command", {
            cmd: commands[index],
            tty: true,
            login: false,
            yield_time_ms: 500,
          });
        } else
          call("write_stdin", {
            session_id: sessions[index],
            chars: prompt + "-" + index + "\n",
            yield_time_ms: 500,
          });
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
      } else if (prompt === "probe-hold") {
        assert.equal(index, 0, "Replayed the active model request");
        response = res;
        res.on("close", () => {
          if (!res.writableEnded)
            fail(Error("Original HTTP response closed early"));
        });
        const item = {
          id: "msg-" + id,
          role: "assistant",
          type: "message",
          content: [],
        };
        send({ type: "response.output_item.added", output_index: 0, item });
        sendDelta = () => {
          assert(
            !res.destroyed && !res.writableEnded,
            "The original response is closed",
          );
          const delta = "marker" + parts.length + " ";
          parts.push(delta);
          send({
            type: "response.output_text.delta",
            item_id: item.id,
            output_index: 0,
            content_index: 0,
            delta,
          });
          trace("stream delta", { delta });
          return delta.trim();
        };
        sendDelta();
        signal();
        await release.promise;
        if (res.destroyed) return;
        item.content.push({
          type: "output_text",
          text: parts.join("") + "reply-" + prompt,
        });
        send({ type: "response.output_item.done", output_index: 0, item });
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
    get active() {
      return response && !response.destroyed && !response.writableEnded;
    },
    delta: () => sendDelta(),
    get expected() {
      return parts.join("") + "reply-probe-hold";
    },
    release: release.resolve,
    submitAnswer() {
      answerAllowed = true;
    },
  };
}
