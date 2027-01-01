import assert from "node:assert/strict";

export function checkRemoteTurn(latest, id, prompt, count) {
  assert.equal(latest.id, id);
  assert.equal(latest.status, "completed");
  assert.deepEqual(
    latest.items
      .filter((item) => item.type === "agentMessage")
      .map((item) => item.text),
    ["done-" + prompt],
  );
  assert.equal(count, 2);
}

export function commandProcess(launches, index, executor) {
  assert.equal(launches.length, index, "Repeated remote command");
  const [commandPid, parent] = launches.at(-1).split(" ").map(Number);
  assert.equal(parent, executor, "The command must run under exec-server");
  return commandPid;
}
