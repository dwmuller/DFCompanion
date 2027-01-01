const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const script = fs.readFileSync(path.join(__dirname, "../../src/web/static/settings.js"), "utf8");

class Element {
  constructor() {
    this.handlers = new Map();
    this.children = new Map();
    this.textContent = "";
    this.hidden = false;
    this.disabled = false;
    this.open = false;
    this.dataset = {};
  }
  addEventListener(name, handler) { this.handlers.set(name, handler); }
  click() { this.handlers.get("click")?.(); }
  querySelector(selector) {
    if (!this.children.has(selector)) this.children.set(selector, new Element());
    return this.children.get(selector);
  }
  querySelectorAll() { return []; }
  focus() {}
  showModal() { this.open = true; }
  close() { this.open = false; }
}

class Select extends Element {
  options = [];
  value = "";
  replaceChildren(...items) { this.options = items; }
}

class Option {
  constructor(textContent, value) { Object.assign(this, { textContent, value }); }
}

function snapshot(changes = {}) {
  const field = (value, names) => ({
    value,
    unavailable: "",
    options: names.map((name) => ({ value: name, label: name.toUpperCase() })),
  });
  return {
    theme: "dark",
    session: changes.session ?? "one",
    fortress: "Boatmurdered",
    default_persona: "None",
    currency: "$",
    enforcement: true,
    spending_limit: 1,
    expenditure: 0.5,
    model: field(changes.model ?? "a", ["a", "b", "c"]),
    persona: field(changes.persona ?? "x", ["x", "y", "z"]),
  };
}

function page({ native = true, response } = {}) {
  const ids = new Map();
  const byId = (id) => {
    if (!ids.has(id)) ids.set(id, new Element());
    return ids.get(id);
  };
  const settings = {};
  for (const name of ["model", "persona"]) {
    const root = new Element();
    const select = new Select();
    root.children.set("select", select);
    settings[name] = { root, select, conflict: root.querySelector(".setting-conflict") };
  }
  const messages = [];
  const requests = [];
  let push;
  const windowObject = {
    ipc: native ? { postMessage: (message) => messages.push(message) } : undefined,
    addEventListener() {},
    close() { messages.push("window.close"); },
  };
  vm.runInNewContext(script, {
    window: windowObject,
    Option,
    URLSearchParams,
    document: {
      documentElement: new Element(),
      getElementById: byId,
      querySelector(selector) {
        const name = /data-setting="(\w+)"/.exec(selector)?.[1];
        return name ? settings[name].root : byId(selector);
      },
    },
    EventSource: class {
      addEventListener(name, handler) {
        if (name === "snapshot") push = (data) => handler({ data: JSON.stringify(data) });
      }
    },
    fetch: async (url, options) => {
      requests.push(Object.fromEntries(options.body));
      return response;
    },
  });
  return {
    push: (changes) => push(snapshot(changes)),
    edit(name, value) {
      settings[name].select.value = value;
      byId("settings-form").handlers.get("change")();
    },
    byId,
    settings,
    messages,
    requests,
    close: () => windowObject.dfcRequestClose(),
    message: (name) => settings[name].conflict.querySelector("p").textContent,
  };
}

const settle = () => new Promise(setImmediate);

test("updates an unedited value silently", () => {
  const current = page();
  current.push();
  current.push({ model: "b" });
  assert.equal(current.settings.model.select.value, "b");
  assert.equal(current.settings.model.conflict.hidden, true);
  assert.equal(current.byId("settings-apply").disabled, true);
});

test("keeps an edit and offers a choice when the value changed elsewhere", () => {
  const current = page();
  current.push();
  current.edit("model", "b");
  current.push({ model: "c" });
  assert.equal(current.settings.model.select.value, "b");
  assert.match(current.message("model"), /Changed elsewhere since you started editing.*C\./);
  assert.equal(current.byId("settings-apply").disabled, true);

  current.settings.model.root.querySelector('[data-conflict="keep"]').click();
  assert.equal(current.settings.model.conflict.hidden, true);
  assert.equal(current.byId("settings-apply").disabled, false);
});

test("can replace an edit with the new value", () => {
  const current = page();
  current.push();
  current.edit("model", "b");
  current.push({ model: "c" });
  current.settings.model.root.querySelector('[data-conflict="use"]').click();
  assert.equal(current.settings.model.select.value, "c");
  assert.equal(current.byId("settings-apply").disabled, true);
});

test("offers only discarding a fortress edit after the fortress changes", () => {
  const current = page();
  current.push();
  current.edit("persona", "y");
  current.push({ session: "two", persona: "z" });
  const { conflict, root } = current.settings.persona;
  assert.equal(root.querySelector('[data-conflict="keep"]').hidden, true);
  assert.match(current.message("persona"), /fortress changed/i);
  assert.equal(current.byId("settings-apply").disabled, true);

  root.querySelector('[data-conflict="use"]').click();
  assert.equal(current.settings.persona.select.value, "z");
  assert.equal(conflict.hidden, true);
});

test("sends each edited value with the value it was edited from", async () => {
  const response = { ok: true, json: async () => ({ error: "", snapshot: snapshot({ model: "b" }) }) };
  const current = page({ response });
  current.push();
  current.edit("model", "b");
  current.byId("settings-form").handlers.get("submit")({ preventDefault() {} });
  await settle();
  assert.deepEqual(current.requests, [{ session: "one", model: "b", model_base: "a" }]);
  assert.equal(current.byId("settings-apply").disabled, true);
});

test("reports unsaved edits to the native window and asks before closing", async () => {
  const current = page();
  current.push();
  current.edit("model", "b");
  assert.deepEqual(current.messages, ["dirty:0", "dirty:1"]);

  current.close();
  assert.equal(current.byId("settings-close-dialog").open, true);
  current.byId("settings-close-dialog").handlers.get("cancel")({ preventDefault() {} });
  await settle();
  assert.equal(current.messages.at(-1), "cancel");
});

test("closes at once when nothing is unsaved", () => {
  const native = page();
  native.push();
  native.close();
  assert.equal(native.messages.at(-1), "close");

  const browser = page({ native: false });
  browser.push();
  browser.byId("settings-close").click();
  assert.deepEqual(browser.messages, ["window.close"]);
});
