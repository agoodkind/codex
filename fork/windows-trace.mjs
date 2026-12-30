// [ag] LLD writes compact traces that can exceed the maximum JavaScript string size.
import { createReadStream } from "node:fs";

export async function readTrace(path) {
  let tail = "";
  const events = [];
  for await (const chunk of createReadStream(path, { encoding: "utf8" })) {
    const records = (tail + chunk).split(/,(?=\{"(?:pid|cat)":)/);
    tail = records.pop();
    for (const record of records) {
      if (record.includes('"name":"Thin backend"') || record.includes('"name":"Total COFF link"')) {
        events.push(JSON.parse(record.replace(/^\{"traceEvents":\[/, "")));
      }
    }
  }
  if (!events.some(event => event.name === "Total COFF link")) {
    throw new Error("Missing LLD link duration in " + path);
  }
  return events;
}
