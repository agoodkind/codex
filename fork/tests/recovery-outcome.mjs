import assert from "node:assert/strict";

export function checkInterruption(
  turns,
  original,
  { expectFailure, expectNotice },
) {
  assert.equal(turns[0].id, original);
  assert.equal(turns[0].status, "interrupted");
  assert.equal(turns.length, expectFailure ? 1 : 2);
  if (expectFailure) return;
  if (expectNotice)
    assert.match(
      turns[0].error?.message,
      /^Codex interrupted this turn to update the background server\. Interruption duration: \d+ ms\.$/,
    );
  assert.equal(turns[1].status, "inProgress");
  assert.notEqual(turns[1].id, original);
}

export function checkContinuation(turns, turn, prompt, hidden) {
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
}
