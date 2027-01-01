import assert from "node:assert/strict";

export const question = "Choose the destination";
export const answer = "Custom destination";

export function lastOutput(input, callId) {
  const outputs = input.filter(
    (item) => item.type === "function_call_output" && item.call_id === callId,
  );
  assert.equal(outputs.length, 1, "Missing or repeated outcome for " + callId);
  return JSON.stringify(outputs[0].output);
}

export function respondToPrompt({
  prompt,
  index,
  input,
  answerAllowed,
  call,
  reply,
}) {
  if (prompt === "probe-plan") {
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
          input.filter((x) => x.type === "function_call_output"),
        ).includes(answer),
        "Missing typed answer",
      );
      reply();
    }
  } else {
    assert.equal(index, 0, "Replayed a side conversation");
    if (prompt.startsWith("probe-side-pty"))
      assert(JSON.stringify(input).includes("<side_conversation>"));
    else
      assert(
        JSON.stringify(input).includes("side-marker-" + prompt),
        "Missing injected side chat context",
      );
    reply();
  }
}
