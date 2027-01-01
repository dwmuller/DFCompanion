const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const scripts = ["ai-configurations.js", "navigation.js"].map((name) =>
  fs.readFileSync(path.join(__dirname, "../../src/web/static", name), "utf8"));

function page() {
  const ids = new Map();
  const documentHandlers = new Map();
  let confirms = 0;
  const document = {
    body: { classList: { contains: () => false } },
    getElementById: (id) => ids.get(id) || null,
    querySelector: (selector) => selector === ".site-navigation" ? navigation : null,
    querySelectorAll: () => [],
    addEventListener(name, handler) {
      if (!documentHandlers.has(name)) documentHandlers.set(name, []);
      documentHandlers.get(name).push(handler);
    },
  };
  class Element {
    constructor(id = "") {
      this.id = id;
      this.dataset = {};
      this.attributes = {};
      this.handlers = new Map();
      this.disabled = false;
      if (id) ids.set(id, this);
    }
    addEventListener(name, handler) { this.handlers.set(name, handler); }
    setAttribute(name, value) { this.attributes[name] = value; }
    removeAttribute(name) { delete this.attributes[name]; }
    hasAttribute(name) { return Object.hasOwn(this.attributes, name); }
    querySelector() { return null; }
    querySelectorAll() { return []; }
    matches(selector) { return selector === ":popover-open" && this.open === true; }
    closest() { return null; }
    showPopover() { this.open = true; }
    hidePopover() { this.open = false; }
    focus() { document.activeElement = this; }
  }
  class Input extends Element {
    constructor(name, checked) {
      super();
      this.name = name;
      this.type = "checkbox";
      this.checked = this.defaultChecked = checked;
    }
  }
  class Select extends Element {
    constructor() {
      super("fortress-persona");
      this.name = "persona_id";
      const options = [
        { value: "", selected: true, defaultSelected: true },
        { value: "scholar", selected: false, defaultSelected: false },
      ];
      this.options = { [Symbol.iterator]: () => options[Symbol.iterator]() };
      this.dataset.original = "";
    }
    get value() { return Array.from(this.options).find((option) => option.selected)?.value ?? ""; }
    set value(value) {
      for (const option of this.options) option.selected = option.value === value;
    }
  }
  const navigation = new Element();
  const lifecycle = new Element("lifecycle-state");
  const indicator = { dataset: { fortressSession: "session-a" } };
  lifecycle.querySelector = (selector) => selector === ".lifecycle-indicator" ? indicator : null;
  const checkin = new Element("checkin-control");
  checkin.querySelector = () => ({ value: "session-a" });
  const fortress = new Element("fortress-settings");
  const trigger = new Element("fortress-settings-trigger");
  const form = new Element("fortress-settings-form");
  const persona = new Select();
  const eventTurns = new Input("event_turns", true);
  const periodicTurns = new Input("periodic_turns", false);
  const error = new Element("fortress-settings-error");
  const status = new Element("fortress-settings-status");
  const controls = [persona, eventTurns, periodicTurns];
  form.elements = controls;
  form.querySelector = (selector) => ids.get(selector.slice(1)) || null;
  form.querySelectorAll = () => controls;
  const actions = ["cancel", "apply", "ok"].map((name) =>
    new Element(`fortress-settings-${name}`));
  fortress.querySelectorAll = (selector) =>
    selector === ".fortress-settings-actions button" ? actions : [];
  for (const id of ["fortress-settings-content", "fortress-settings-heading",
    "fortress-settings-name", "navigation-toggle", "chat-status"]) new Element(id);
  const confirm = () => { confirms++; return true; };
  const context = {
    document, Element, HTMLInputElement: Input, HTMLSelectElement: Select,
    HTMLTextAreaElement: class extends Element {}, HTMLDetailsElement: class extends Element {},
    MutationObserver: class { observe() {} },
    window: { addEventListener() {}, confirm }, confirm,
    getComputedStyle: () => ({ display: "block" }),
    htmx: { trigger() {} }, location: { pathname: "/", hash: "" },
    URL, URLSearchParams, queueMicrotask,
  };
  vm.createContext(context);
  for (const script of scripts) vm.runInContext(script, context);

  function emit(name, target, ctx = {}) {
    const event = { target, detail: { ctx }, preventDefault() {}, stopImmediatePropagation() {} };
    for (const handler of documentHandlers.get(name) || []) handler(event);
  }
  function save(action, response, text = "") {
    fortress.handlers.get("submit")({
      target: form, submitter: { value: action }, preventDefault() {}, stopImmediatePropagation() {},
    });
    emit("htmx:before:request", form);
    assert.equal(status.textContent, "Saving...");
    assert.equal(fortress.attributes["aria-busy"], "true");
    emit("htmx:finally:request", form, { response, text });
  }
  trigger.handlers.get("click")();
  return {
    fortress, form, persona, eventTurns, periodicTurns, error, status, actions, save,
    cancel() { fortress.handlers.get("click")({ target: actions[0] }); },
    changed() { return vm.runInContext("formHasChanges", context)(form, true, true); },
    get confirms() { return confirms; },
  };
}

test("OK completes a successful 204 save and closes without a discard warning", () => {
  const current = page();
  current.eventTurns.checked = false;
  current.periodicTurns.checked = true;
  current.save("ok", { status: 204 });
  assert.equal(current.status.textContent, "");
  assert.equal(current.fortress.open, false);
  assert.equal(current.fortress.attributes["aria-busy"], undefined);
  assert.equal(current.changed(), false);
  assert.equal(current.confirms, 0);
});

test("Apply makes the saved Persona and check-in choices the new clean baseline", () => {
  const current = page();
  current.persona.value = "scholar";
  current.eventTurns.checked = false;
  current.save("apply", { status: 204 });
  assert.equal(current.status.textContent, "");
  assert.equal(current.fortress.open, true);
  assert.equal(current.persona.dataset.original, "scholar");
  assert.equal(current.changed(), false);
  assert.equal(current.confirms, 1);
  assert.equal(current.actions[0].disabled, false);
  current.periodicTurns.checked = true;
  assert.equal(current.changed(), true);
  current.cancel();
  assert.equal(current.confirms, 2);
  assert.equal(current.fortress.open, false);
});

test("failed and unconfirmed saves retain edits and display an error", () => {
  for (const response of [undefined, { status: 409 }, { status: 304 }]) {
    const current = page();
    current.eventTurns.checked = false;
    current.save("ok", response);
    assert.match(current.error.textContent, /could not confirm/i);
    assert.equal(current.status.textContent, "");
    assert.equal(current.fortress.open, true);
    assert.equal(current.changed(), true);
    assert.equal(current.actions.every((button) => !button.disabled), true);
  }
});
