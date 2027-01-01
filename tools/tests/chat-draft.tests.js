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

function page(sessionStorage, autofocus = true) {
  const handlers = new Map();
  let document;
  const element = () => {
    const listeners = new Map();
    return {
      addEventListener(name, callback) { listeners.set(name, callback); },
      dispatch(name, event) { listeners.get(name)(event); },
      querySelectorAll: () => [],
      children: [],
      replaceChildren(...children) { this.children = children; },
      dataset: {},
      checked: false,
      defaultChecked: false,
      textContent: "",
      style: {},
      getBoundingClientRect: () => ({ height: 80 }),
      setAttribute() {},
      focus() { document.activeElement = this; },
    };
  };
  const elements = Object.fromEntries([
    "notifications", "show-game-events", "show-status", "show-diagnostic",
    "show-tracing", "show-automatic", "event-turns", "periodic-turns", "message",
    "chat-draft-status", "chat-divider", "command-output", "chat-form", "chat-send",
    "copy-dfhack-command", "copy-conversation", "chat-focus-preference",
    "chat-focus-setting-status",
  ].map((id) => [id, element()]));
  elements.message.value = "";
  elements["chat-focus-preference"].dataset.enabled = String(autofocus);
  elements.notifications.dataset.historyLimit = "100";
  const conversation = { clientHeight: 328 };
  const windowHandlers = new Map();
  const window = {
    innerHeight: 1000,
    addEventListener: (name, callback) => windowHandlers.set(name, callback),
  };
  document = {
    getElementById: (id) => elements[id] ?? null,
    body: {},
    documentElement: { scrollHeight: 1000 },
    querySelector: () => conversation,
    addEventListener: (name, callback) => {
      if (!handlers.has(name)) handlers.set(name, []);
      handlers.get(name).push(callback);
    },
  };
  document.activeElement = document.body;
  elements["chat-send"].id = "chat-send";
  vm.runInNewContext(script, {
    document, window, sessionStorage, localStorage: storage(),
    getComputedStyle: () => ({ minHeight: "128px" }),
    ResizeObserver: class { observe() {} unobserve() {} },
    queueMicrotask,
  });
  return {
    elements, document, window, conversation,
    resize: () => windowHandlers.get("resize")(),
    emit: (name, event = {}) => {
      for (const handler of handlers.get(name) ?? []) handler(event);
    },
  };
}

test("should focus the replacement editor after a successful chat request", async () => {
  const current = page(storage());
  const replacement = current.elements.message = {
    value: "", style: {}, focus() { current.document.activeElement = this; },
  };
  current.emit("htmx:after:swap");
  current.elements["chat-form"].dispatch("htmx:finally:request");
  await new Promise(queueMicrotask);
  assert.equal(current.document.activeElement, replacement);
});

test("should retain the conversation when management or chat forms reset", () => {
  const current = page(storage());
  const messages = [{ textContent: "Player question" }, { textContent: "Companion reply" }];
  const notifications = current.elements.notifications;
  notifications.replaceChildren(...messages);
  for (const id of ["persona-form-chronicler", "new-persona", "new-provider", "chat-form"]) {
    current.emit("reset", { target: { id } });
    assert.deepEqual(notifications.children, messages, id);
  }
});

test("should ignore form resets that bubble from a notification's rollback controls", () => {
  const current = page(storage());
  const notifications = current.elements.notifications;
  const messages = [{ textContent: "Player question with rollback controls" }];
  notifications.replaceChildren(...messages);
  notifications.dispatch("reset", { target: { className: "rollback-form" } });
  assert.deepEqual(notifications.children, messages);
});

test("should clear the conversation when the notification stream requests a reset", () => {
  const current = page(storage());
  const notifications = current.elements.notifications;
  notifications.replaceChildren({ textContent: "Old message" });
  notifications.dispatch("reset", { target: notifications, detail: { data: "", id: "" } });
  assert.deepEqual(notifications.children, []);
});

test("should restore focus after a failed chat request without clearing the draft", async () => {
  const current = page(storage(new Map([[key, "/bad"]])));
  current.elements["chat-form"].dispatch("htmx:finally:request");
  await new Promise(queueMicrotask);
  assert.equal(current.document.activeElement, current.elements.message);
  assert.equal(current.elements.message.value, "/bad");
});

test("should return focus to the editor after using the send button", async () => {
  const current = page(storage());
  current.document.activeElement = current.elements["chat-send"];
  current.elements["chat-form"].dispatch("htmx:finally:request");
  await new Promise(queueMicrotask);
  assert.equal(current.document.activeElement, current.elements.message);
});

test("should not steal focus from another control after a chat request", async () => {
  const current = page(storage());
  const other = {};
  current.document.activeElement = other;
  current.elements["chat-form"].dispatch("htmx:finally:request");
  await new Promise(queueMicrotask);
  assert.equal(current.document.activeElement, other);
});

test("should not restore focus when automatic chat focus is disabled", async () => {
  const current = page(storage(), false);
  current.elements["chat-form"].dispatch("htmx:finally:request");
  await new Promise(queueMicrotask);
  assert.equal(current.document.activeElement, current.document.body);
});

test("should use the latest focus setting after it changes", async () => {
  const current = page(storage());
  current.elements["chat-focus-preference"].dataset.enabled = "false";
  current.elements["chat-form"].dispatch("htmx:finally:request");
  await new Promise(queueMicrotask);
  assert.equal(current.document.activeElement, current.document.body);
});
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
  current.elements.message = { value: "", style: {} };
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
  current.elements.message = { value: "rolled-back message\ncurrent draft", style: {} };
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

test("should keep the keyboard-resized editor height after the editor is replaced", () => {
  const current = page(storage());
  current.elements["chat-divider"].dispatch("keydown", {
    key: "ArrowUp",
    preventDefault() {},
  });
  assert.equal(current.elements.message.style.height, "96px");

  current.elements.message = { value: "", style: {} };
  current.emit("htmx:after:swap");
  assert.equal(current.elements.message.style.height, "96px");
});

test("should fit a resized editor when the window shrinks and restore it when space returns", () => {
  const current = page(storage());
  current.elements["chat-divider"].dispatch("keydown", {
    key: "ArrowUp",
    preventDefault() {},
  });
  current.conversation.clientHeight = 128;
  current.document.documentElement.scrollHeight = 1040;
  current.resize();
  assert.equal(current.elements.message.style.height, "80px");

  current.conversation.clientHeight = 328;
  current.document.documentElement.scrollHeight = 1000;
  current.resize();
  assert.equal(current.elements.message.style.height, "96px");
});
