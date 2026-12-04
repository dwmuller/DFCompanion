const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const script = fs.readFileSync(path.join(__dirname, "../../src/web/static/app.js"), "utf8");
const key = "dfcompanion-chat-draft";

function storage(values = new Map()) {
  return {
    getItem: (name) => values.get(name) ?? null,
    setItem: (name, value) => values.set(name, value),
    removeItem: (name) => values.delete(name),
  };
}

function page(sessionStorage) {
  const handlers = new Map();
  const element = () => ({
    addEventListener() {},
    querySelectorAll: () => [],
    dataset: {},
    checked: false,
    defaultChecked: false,
    textContent: "",
  });
  const elements = Object.fromEntries([
    "notifications", "show-game-events", "show-status", "show-diagnostic",
    "show-tracing", "event-turns", "periodic-turns", "message",
    "chat-draft-status", "copy-dfhack-command", "copy-conversation",
  ].map((id) => [id, element()]));
  elements.message.value = "";
  elements.notifications.dataset.historyLimit = "100";
  const document = {
    getElementById: (id) => elements[id] ?? null,
    addEventListener: (name, callback) => {
      if (!handlers.has(name)) handlers.set(name, []);
      handlers.get(name).push(callback);
    },
  };
  vm.runInNewContext(script, { document, sessionStorage, localStorage: storage() });
  return {
    elements,
    emit: (name, event = {}) => {
      for (const handler of handlers.get(name) ?? []) handler(event);
    },
  };
}

test("should restore an unfinished draft when the chat page is reopened", () => {
  const saved = storage();
  const first = page(saved);
  first.elements.message.value = "A question\nwith two lines";
  first.emit("input", { target: first.elements.message });

  const reopened = page(saved);
  assert.equal(reopened.elements.message.value, "A question\nwith two lines");
});

test("should clear the saved draft when a successful send replaces the editor", () => {
  const saved = storage(new Map([[key, "question"]]));
  const current = page(saved);
  current.elements.message = { value: "" };
  current.emit("htmx:after:swap");
  assert.equal(saved.getItem(key), null);
});

test("should retain the draft when an error swaps only the status", () => {
  const saved = storage(new Map([[key, "question"]]));
  const current = page(saved);
  current.emit("htmx:after:swap");
  assert.equal(saved.getItem(key), "question");
});

test("should preserve rollback text when the server replaces the editor", () => {
  const saved = storage(new Map([[key, "current draft"]]));
  const current = page(saved);
  current.elements.message = { value: "rolled-back message\ncurrent draft" };
  current.emit("htmx:after:swap");
  assert.equal(page(saved).elements.message.value, "rolled-back message\ncurrent draft");
});

test("should warn when browser session storage is unavailable", () => {
  const blocked = {
    getItem() { throw new Error("blocked"); },
    setItem() { throw new Error("blocked"); },
    removeItem() { throw new Error("blocked"); },
  };
  const current = page(blocked);
  assert.match(current.elements["chat-draft-status"].textContent, /could not be restored/);
  current.elements.message.value = "question";
  current.emit("input", { target: current.elements.message });
  assert.match(current.elements["chat-draft-status"].textContent, /could not be saved or cleared/);
});
