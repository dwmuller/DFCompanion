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
    this.attributes = {};
    this.textContent = "";
    this.hidden = false;
    this.disabled = false;
    this.open = false;
    this.dataset = {};
  }
  addEventListener(name, handler) { this.handlers.set(name, handler); }
  click() { return this.handlers.get("click")?.(); }
  setAttribute(name, value) { this.attributes[name] = value; }
  removeAttribute(name) { delete this.attributes[name]; }
  querySelector(selector) {
    if (!this.children.has(selector)) this.children.set(selector, new Element());
    return this.children.get(selector);
  }
  querySelectorAll() { return []; }
  focus() { Element.focused = this; }
  showModal() { this.open = true; }
  close() { this.open = false; }
}

class Control extends Element {
  options = [];
  value = "";
  checked = false;
  replaceChildren(...items) { this.options = items; }
}

class Option {
  constructor(textContent, value) { Object.assign(this, { textContent, value }); }
}

const checkboxes = ["event_turns", "periodic_turns", "enforcement", "pause_game"];
const initial = {
  currency: "$", default_persona: "x", model: "a",
  persona: "x", event_turns: "false", periodic_turns: "true",
  enforcement: "true", pause_game: "false", spending_limit: "2",
};
const choices = { currency: ["$", "€"], default_persona: ["x", "y"], model: ["a", "b", "c"], persona: ["x", "y", "z"] };

function snapshot({ session = "one", unavailable = "", ...values } = {}) {
  return {
    theme: "dark",
    session,
    fortress: "Boatmurdered",
    fortress_unavailable: unavailable,
    currency: "$",
    expenditure: "0.5",
    budget_error: "",
    lists: {},
    fields: Object.fromEntries(Object.entries({ ...initial, ...values }).map(([name, value]) => [name, {
      value,
      options: (choices[name] ?? []).map((choice) => ({ value: choice, label: choice.toUpperCase() })),
    }])),
  };
}

function page({ native = true, response, hash = "", confirm = true } = {}) {
  const elements = new Map();
  const get = (key, create = () => new Element()) => {
    if (!elements.has(key)) elements.set(key, create());
    return elements.get(key);
  };
  const byId = (id) => get(`#${id}`, () => {
    if (!id.startsWith("setting-")) return new Element();
    const control = new Control();
    control.type = checkboxes.includes(id.slice(8)) ? "checkbox" : id === "setting-spending_limit" ? "number" : "select-one";
    return control;
  });
  const messages = [];
  const requests = [];
  const collections = { drafts: new Set(), saved: [], reverted: [], invalid: new Set(), reported: [], result: true, saving: false };
  let push;
  const windowObject = {
    ipc: native ? { postMessage: (message) => messages.push(message) } : undefined,
    addEventListener() {},
    close() { messages.push("window.close"); },
    confirm: () => confirm,
  };
  const context = vm.createContext({
    window: windowObject,
    location: { hash },
    Option,
    URLSearchParams,
    shownItems: [],
    showRow(item) { context.shownItems.push(item.id); },
    optionFor: (item) => item.option,
    collectionHasDrafts: (name) => collections.drafts.has(name),
    collectionIsSaving: () => collections.saving,
    refreshCollections() {},
    collectionIsValid: (name) => !collections.invalid.has(name),
    reportCollectionProblem: (name) => collections.reported.push(name),
    revertCollection(name, closing) {
      collections.reverted.push([name, closing]);
      collections.drafts.delete(name);
    },
    async saveCollection(name) {
      collections.saved.push(name);
      if (collections.result) collections.drafts.delete(name);
      return collections.result;
    },
    document: {
      documentElement: new Element(),
      addEventListener() {},
      getElementById: byId,
      querySelector: (selector) => get(selector),
    },
    EventSource: class {
      addEventListener(name, handler) {
        if (name === "snapshot") push = (data) => handler({ data: JSON.stringify(data) });
      }
    },
    fetch: async (url, options) => {
      requests.push(Object.fromEntries(options.body ?? []));
      return response;
    },
  });
  vm.runInContext(script, context);
  const field = (name) => get(`[data-setting="${name}"]`);
  return {
    context,
    push: (changes) => push(snapshot(changes)),
    control: (name) => byId(`setting-${name}`),
    edit(name, value) {
      const control = byId(`setting-${name}`);
      if (control.type === "checkbox") control.checked = value;
      else control.value = value;
      control.handlers.get("change")();
    },
    byId,
    conflict: (name) => field(name).querySelector(".setting-conflict"),
    button: (name, which) => field(name).querySelector(`[data-conflict="${which}"]`),
    message: (name) => field(name).querySelector(".setting-conflict").querySelector("p").textContent,
    dot: (name) => get(`[data-page-link="${name}"]`).querySelector(".settings-dot"),
    revert: (name) => get(`[data-page="${name}"] [data-revert]`),
    link: (name) => get(`[data-page-link="${name}"]`),
    focused: () => Element.focused,
    section: (name) => get(`[data-page="${name}"]`),
    apply: byId("settings-apply"),
    collections,
    messages,
    requests,
    close: () => windowObject.dfcRequestClose(),
    cancelDialog: () => byId("settings-close-dialog").handlers.get("cancel")({ preventDefault() {} }),
  };
}

const settle = () => new Promise(setImmediate);
const ok = (changes) => ({ ok: true, json: async () => ({ error: "", snapshot: snapshot(changes) }) });

test("choosing a page selects its tab and keeps the focus there", () => {
  const current = page();
  const names = ["general", "fortress", "personas", "models", "providers", "keys", "spending"];
  const tabStops = () => names.filter((name) => current.link(name).attributes.tabindex === "0");
  assert.deepEqual(tabStops(), ["general"]);
  current.link("models").click();
  assert.equal(current.section("models").hidden, false);
  assert.equal(current.section("general").hidden, true);
  assert.deepEqual(tabStops(), ["models"]);
  assert.deepEqual(names.filter((name) => current.link(name).attributes["aria-selected"] === "true"), ["models"]);
  assert.equal(current.focused(), current.link("models"));
});

test("closing waits while a new provider is being added", () => {
  const current = page({});
  const dialog = current.byId("new-provider-dialog");
  dialog.open = true;
  current.context.requestClose();
  assert.match(dialog.querySelector("[data-new-provider-error]").textContent, /Save or cancel this provider/);
  assert.notEqual(current.messages.at(-1), "close");
  dialog.open = false;
  current.context.requestClose();
  assert.equal(current.messages.at(-1), "close");
});

test("following links between items offers the way back, one step at a time", () => {
  const current = page({ hash: "#models" });
  const item = (id, name) => {
    const element = Object.assign(current.byId(id), { id, option: new Element() });
    element.option.querySelector("[data-row-label]").textContent = name;
    return element;
  };
  const link = (from, itemLink, itemId) =>
    Object.assign(new Element(), { dataset: { itemLink, itemId }, closest: () => from });
  const back = current.byId("settings-back");
  const profile = item("models-item-m1", "Fast");
  const provider = item("providers-item-p1", "OpenRouter");
  const key = item("keys-item-p1", "OpenRouter");
  const shown = () => ["models", "providers", "keys"].filter((name) => !current.section(name).hidden);
  const name = () => back.querySelector("[data-back-name]").textContent;
  assert.equal(back.hidden, true);

  current.context.followLink(link(profile, "providers", "p1"));
  assert.deepEqual([shown(), back.hidden, name()], [["providers"], false, "Fast"]);
  assert.equal(current.focused(), provider.option);
  current.context.followLink(link(provider, "keys", "p1"));
  assert.deepEqual([shown(), name()], [["keys"], "OpenRouter"]);
  assert.equal(current.focused(), key.option);

  back.click();
  assert.deepEqual([shown(), name()], [["providers"], "Fast"]);
  back.click();
  assert.deepEqual([shown(), back.hidden], [["models"], true]);
  assert.equal(current.focused(), profile.querySelector('[data-item-link="providers"]'));
  assert.deepEqual([...current.context.shownItems],
    ["providers-item-p1", "keys-item-p1", "providers-item-p1", "models-item-m1"]);

  current.context.followLink(link(profile, "providers", "p1"));
  current.link("general").click();
  assert.equal(back.hidden, true);
});

test("updates an unedited value silently", () => {
  const current = page();
  current.push();
  current.push({ model: "b", enforcement: "false" });
  assert.equal(current.control("model").value, "b");
  assert.equal(current.control("enforcement").checked, false);
  assert.equal(current.conflict("model").hidden, true);
  assert.equal(current.apply.disabled, true);
});

test("keeps an edit and offers a choice when the value changed elsewhere", () => {
  const current = page();
  current.push();
  current.edit("model", "b");
  current.push({ model: "c" });
  assert.equal(current.control("model").value, "b");
  assert.match(current.message("model"), /Changed elsewhere since you started editing.*C\./);
  current.apply.click();
  assert.deepEqual(current.requests, []);
  assert.match(current.byId("settings-status").textContent, /resolve/i);

  current.button("model", "keep").click();
  assert.equal(current.conflict("model").hidden, true);
  assert.equal(current.apply.disabled, false);
});

test("can replace an edit with the new value", () => {
  const current = page();
  current.push();
  current.edit("model", "b");
  current.push({ model: "c" });
  current.button("model", "use").click();
  assert.equal(current.control("model").value, "c");
  assert.equal(current.apply.disabled, true);
});

test("names the new limit, and leaves global settings alone when the fortress changes", () => {
  const current = page({ hash: "#spending" });
  current.push();
  current.edit("spending_limit", "5");
  current.push({ spending_limit: "3" });
  assert.match(current.message("spending_limit"), /New value: 3\./);
  current.push({ session: "two" });
  assert.equal(current.conflict("enforcement").hidden, true);
});

test("offers only discarding a fortress edit after the fortress changes", () => {
  const current = page({ hash: "#fortress" });
  current.push();
  current.edit("persona", "y");
  current.edit("event_turns", true);
  current.push({ session: "two", persona: "z" });
  for (const name of ["persona", "event_turns"]) {
    assert.equal(current.button(name, "keep").hidden, true);
    assert.match(current.message(name), /fortress changed/i);
  }
  current.apply.click();
  assert.deepEqual(current.requests, []);

  current.button("persona", "use").click();
  assert.equal(current.control("persona").value, "z");
  assert.equal(current.conflict("persona").hidden, true);
});

test("disables fortress settings while they are unavailable", () => {
  const current = page();
  current.push({ unavailable: "Load a fortress." });
  assert.equal(current.control("persona").disabled, true);
  assert.equal(current.control("model").disabled, false);
  current.push();
  assert.equal(current.control("persona").disabled, false);
});

test("Apply saves every page's edits without leaving the shown page", async () => {
  const saved = [{ model: "b" }, { model: "b", spending_limit: "5" }];
  const response = { ok: true, json: async () => ({ error: "", snapshot: snapshot(saved.shift()) }) };
  const current = page({ hash: "#keys", response });
  current.push();
  current.edit("model", "b");
  current.edit("spending_limit", "5");
  current.collections.drafts.add("personas");
  assert.equal(current.apply.disabled, false);
  current.apply.click();
  await settle();
  assert.deepEqual(current.requests, [
    { session: "one", model: "b", model_base: "a" },
    { session: "one", spending_limit: "5", spending_limit_base: "2" },
  ]);
  assert.deepEqual(current.collections.saved, ["personas"]);
  assert.equal(current.section("keys").hidden, false);
  assert.equal(current.apply.disabled, true);
});

test("Apply sends nothing and shows the page while one has an invalid value", async () => {
  const current = page();
  current.push();
  current.edit("model", "b");
  current.collections.drafts.add("providers");
  current.collections.invalid.add("providers");
  current.apply.click();
  await settle();
  assert.deepEqual(current.requests, []);
  assert.deepEqual(current.collections.reported, ["providers"]);
  assert.equal(current.section("providers").hidden, false);
});

test("Revert page drops only its own page's edits", () => {
  const current = page();
  current.push();
  current.edit("model", "b");
  current.edit("spending_limit", "5");
  assert.equal(current.revert("fortress").disabled, true);
  current.revert("general").click();
  assert.equal(current.control("model").value, "a");
  assert.equal(current.control("spending_limit").value, "5");
  assert.equal(current.apply.disabled, false);
});

test("keeps an edit made while an earlier one was being saved", async () => {
  const current = page({ response: ok({ model: "b" }) });
  current.push();
  current.edit("model", "b");
  current.apply.click();
  current.edit("model", "c");
  await settle();
  assert.equal(current.control("model").value, "c");
  assert.equal(current.conflict("model").hidden, true);
  assert.equal(current.apply.disabled, false);
});

test("notes the cost of changing the fortress Persona while it is edited", () => {
  const current = page({ hash: "#fortress" });
  current.push();
  const note = current.byId("setting-persona-cost");
  assert.equal(note.textContent, "");
  current.edit("persona", "y");
  assert.match(note.textContent, /cost more/);
  current.edit("persona", "x");
  assert.equal(note.textContent, "");
});

test("Enter in the spending limit does not save", async () => {
  const current = page({ hash: "#spending" });
  current.push();
  current.edit("spending_limit", "5");
  current.control("spending_limit").handlers.get("keydown")?.({ key: "Enter", preventDefault() {} });
  await settle();
  assert.deepEqual(current.requests, []);
  assert.equal(current.apply.disabled, false);
});

test("an amount is unsaved only when its value differs, and typing it is not disturbed", () => {
  const current = page({ hash: "#spending" });
  current.push();
  current.edit("spending_limit", "2.50");
  assert.equal(current.dot("spending").hidden, false);
  current.edit("spending_limit", "2.0");
  assert.equal(current.dot("spending").hidden, true);
  current.push();
  assert.equal(current.control("spending_limit").value, "2.0");
  current.push({ spending_limit: "3" });
  assert.equal(current.control("spending_limit").value, "3");
});

test("opens the page named in the address", () => {
  const current = page({ hash: "#spending" });
  assert.equal(current.section("spending").hidden, false);
  assert.equal(current.section("general").hidden, true);
});

test("marks the sidebar entry of a collection with edits", () => {
  const current = page();
  current.collections.drafts.add("personas");
  current.push();
  assert.equal(current.dot("personas").hidden, false);
  assert.equal(current.dot("models").hidden, true);
});

test("reports unsaved edits to the native window and asks before closing", async () => {
  const current = page();
  current.push();
  current.edit("model", "b");
  assert.deepEqual(current.messages, ["dirty:0", "dirty:1"]);

  current.close();
  assert.equal(current.byId("settings-close-dialog").open, true);
  current.cancelDialog();
  await settle();
  assert.equal(current.messages.at(-1), "cancel");
});

test("does not close during a save", () => {
  const current = page();
  current.push();
  current.collections.saving = true;
  current.close();
  assert.equal(current.messages.at(-1), "cancel");
  assert.match(current.byId("settings-status").textContent, /wait/i);
});

function closeWith(current, answer) {
  return vm.runInContext(`answerClose(${JSON.stringify(answer)})`, current.context);
}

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

test("Save all saves choices first and providers after the profiles that use them", async () => {
  const current = page({ response: ok({ model: "b" }) });
  current.push();
  current.edit("model", "b");
  for (const name of ["providers", "personas", "models"]) current.collections.drafts.add(name);
  await closeWith(current, "save");
  assert.equal(current.requests.length, 1);
  assert.deepEqual(current.collections.saved, ["models", "providers", "personas"]);
  assert.equal(current.messages.at(-1), "close");
});

test("Save all stops at the page that could not be saved and stays open", async () => {
  const current = page();
  current.push();
  current.collections.drafts.add("models").add("personas");
  current.collections.result = false;
  await closeWith(current, "save");
  assert.deepEqual(current.collections.saved, ["models"]);
  assert.equal(current.section("models").hidden, false);
  assert.equal(current.messages.at(-1), "cancel");
});

test("Discard drops every page's edits before closing", async () => {
  const current = page();
  current.push();
  current.edit("model", "b");
  current.collections.drafts.add("providers");
  await closeWith(current, "discard");
  assert.equal(current.control("model").value, "a");
  assert.deepEqual(current.collections.reverted, [["providers", true]]);
  assert.deepEqual(current.messages.slice(-2), ["dirty:0", "close"]);
});
