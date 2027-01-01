const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const script = fs.readFileSync(path.join(__dirname, "../../src/web/static/ai-configurations.js"), "utf8");

function page() {
  const handlers = new Map();
  const ids = new Map();
  const document = {
    body: { classList: { contains: () => false } },
    getElementById: (id) => ids.get(id) || null,
    querySelector: (selector) => ids.get(selector.slice(1)) || null,
    querySelectorAll: () => [],
    createElement: () => new Element(),
    addEventListener(name, handler, capture = false) {
      if (!handlers.has(name)) handlers.set(name, []);
      handlers.get(name).push({ handler, capture });
    },
  };
  class Element {
    constructor(id = "", attributes = {}, parent = null) {
      this.id = id;
      this.attributes = { ...attributes };
      this.parentElement = parent;
      this.children = [];
      parent?.children.push(this);
      this.dataset = {};
      this.queries = {};
      this.rows = [];
      this.hidden = false;
      this.disabled = false;
      if (id) ids.set(id, this);
    }
    hasAttribute(name) { return Object.hasOwn(this.attributes, name); }
    getAttribute(name) { return this.attributes[name] ?? null; }
    setAttribute(name, value) { this.attributes[name] = value; }
    removeAttribute(name) { delete this.attributes[name]; }
    matches(selector) {
      if (selector === ":popover-open") return this.closed === false;
      return selector.split(",").some((part) => {
        const attribute = part.trim().match(/^\[([^\]=]+)(?:=(?:"([^"]*)"|([^\]]*)))?\]$/);
        const value = attribute?.[2] ?? attribute?.[3];
        return part.trim() === `#${this.id}` || attribute &&
          (value === undefined ? this.hasAttribute(attribute[1]) :
            this.getAttribute(attribute[1]) === value);
      });
    }
    closest(selector) {
      if (selector === '[aria-busy="true"]') {
        return this.attributes["aria-busy"] === "true" ? this : this.parentElement?.closest(selector) || null;
      }
      return this.matches(selector) ? this : this.parentElement?.closest(selector) || null;
    }
    contains(target) { return !!target && (target === this || this.contains(target.parentElement)); }
    querySelector(selector) {
      if (selector === '[aria-selected="true"]') {
        return this.querySelectorAll('[role="option"]').find((option) =>
          option.getAttribute("aria-selected") === "true") || null;
      }
      return this.queries[selector] || null;
    }
    querySelectorAll(selector) {
      if (selector === "details") return this.disclosures || [];
      const descendants = this.children.flatMap((child) => [child, ...child.querySelectorAll("*")]);
      if (selector === "*") return descendants;
      if (selector === "[id]") return descendants.filter((child) => child.id);
      if (selector === '[role="option"]') return descendants.filter((child) => child.matches(selector));
      if (selector === "[data-unassigned-key]") return descendants.filter((child) => child.matches(selector));
      return selector.includes("[data-draft-row]") ? this.rows : [];
    }
    addEventListener() {}
    focus() { document.activeElement = this; }
    select() { this.selected = true; }
    replaceChildren(...children) {
      this.queries = {};
      this.children = children;
      for (const child of children) child.parentElement = this;
    }
    scrollIntoView() {}
    remove() {
      const parent = this.parentElement;
      parent.children.splice(parent.children.indexOf(this), 1);
      parent.rows.splice(parent.rows.indexOf(this), 1);
      this.parentElement = null;
    }
    hidePopover() { this.closed = true; }
    showPopover() { this.closed = false; }
  }
  class Input extends Element {
    constructor(name, value, parent) {
      super("", {}, parent);
      this.name = name;
      this.type = "text";
      this.value = this.defaultValue = value;
    }
  }
  const popover = new Element("management-popover");
  popover.scrollTop = 73;
  const content = new Element("management-content", {}, popover);
  new Element("management-status", {}, popover);
  let confirms = 0;
  const context = {
    document, Element, HTMLInputElement: Input, HTMLTextAreaElement: class {}, HTMLSelectElement: class {},
    HTMLDetailsElement: class extends Element {},
    window: { addEventListener() {}, confirm() { confirms++; return true; } },
    htmx: { trigger() {}, process(element) { element.processed = true; } }, URL, URLSearchParams, queueMicrotask, Event,
    FormData: class extends Map {
      constructor(form) { super(form.elements.filter((e) => !e.disabled).map((e) => [e.name, e.value])); }
    },
    DOMParser: class {
      parseFromString(text) {
        return {
          querySelector: (selector) => text.includes(`id="${selector.slice(1)}"`) ? {} : null,
          getElementById: (id) => text.includes(`id="${id}"`) ? {} : null,
        };
      }
    },
  };
  vm.createContext(context);
  vm.runInContext(script, context);

  function row(list, id, name) {
    const item = new Element("", { "data-draft-row": "" }, list);
    item.dataset = { id, rowName: name };
    const form = new Element("", { "data-draft-form": "" }, item);
    const details = new Element("", {}, form);
    details.open = false;
    const summary = new Element("", {}, details);
    const marker = new Element("", {}, summary);
    form.elements = [new Input("name", name, details), new Input("persona_text", `${name} instructions`, details)];
    form.elements.namedItem = (name) => form.elements.find((control) => control.name === name) || null;
    form.elements[0].id = `persona-name-${id || "new"}`;
    const label = new Element("", { for: form.elements[0].id }, form);
    const help = new Element(`persona-help-${id || "new"}`, {}, form);
    const helpButton = new Element("", { popovertarget: help.id }, form);
    form.elements[1].setAttribute("aria-describedby", `management-error ${help.id}`);
    const discovery = new Element("model-discovery-new", {}, form);
    const refresh = new Element("", { "hx-target": `#${discovery.id}` }, form);
    if (!id) {
      const number = new Input("draft_number", "", form);
      number.type = "hidden";
      form.elements.push(number);
    }
    form.reset = () => { for (const control of form.elements) control.value = control.defaultValue; };
    form.checkValidity = () => true;
    form.reportValidity = () => { form.reported = true; };
    const deleted = new Element("", {}, item);
    const undo = new Element("", { "data-undo-delete": "" }, deleted);
    deleted.hidden = true;
    deleted.queries = { "[data-deleted-label]": new Element(), button: undo };
    details.queries.summary = summary;
    item.disclosures = [details];
    item.queries = {
      details, form, '[name="name"]': form.elements[0],
      "[data-row-label]": new Element("", {}, summary),
      "[data-dirty-marker]": marker, "[data-deleted-row]": deleted,
    };
    const fixture = {
      item, details, summary, marker, form, deleted, undo,
      deleteButton: new Element("", { "data-stage-delete": "" }, form),
      name: form.elements[0], label, help, helpButton, discovery, refresh,
    };
    item.fixture = fixture;
    return fixture;
  }
  function list(names = ["Chronicler", "Scholar"]) {
    const root = new Element("management-list", {}, content);
    root.dataset = { managementKind: "personas", baseline: "saved baseline" };
    const rows = names.map((name, i) => row(root, `persona-${i}`, name));
    root.rows = rows.map((r) => r.item);
    const template = new Element();
    template.content = { firstElementChild: { cloneNode: () => row(root, "", "").item } };
    const container = new Element();
    container.append = (item) => { root.rows.push(item); rows.push(item.fixture); };
    const add = new Element("", { "data-management-add": "" }, root);
    const apply = new Element("", {}, root);
    const ok = new Element("", {}, root);
    const error = new Element("management-error", {}, root);
    root.queries = {
      "[data-management-apply]": apply,
      'button[name="action"][value="ok"]': ok,
      "#management-error, [data-key-error]": error,
      "[data-new-row]": template,
      ".management-rows": container,
      "[data-management-add]": add,
    };
    const save = new Element("management-save", {}, root);
    const draft = { value: "" };
    save.elements = { namedItem: () => draft };
    content.queries["#management-list"] = root;
    return { root, rows, apply, ok, error, save, draft, add };
  }
  function emit(name, target = document, ctx = {}, properties = {}) {
    const event = {
      target, detail: { ctx }, prevented: false, pending: [],
      preventDefault() { this.prevented = true; },
      stopImmediatePropagation() { this.stopped = true; },
      ...properties,
    };
    const ordered = [...handlers.get(name) || []].sort((a, b) => Number(b.capture) - Number(a.capture));
    for (const { handler } of ordered) {
      const result = handler(event);
      if (result?.then) event.pending.push(result);
      if (event.stopped) break;
    }
    return event;
  }
  return { document, ids, context, content, popover, list, emit, get confirms() { return confirms; } };
}

function modelPicker(current, id = "profile") {
  const Element = current.context.Element;
  const form = new Element("", { "data-configuration-form": "" }, current.content);
  const picker = new Element("", { "data-model-picker": "" }, form);
  const input = new current.context.HTMLInputElement("model_id", "manual-model", picker);
  input.setAttribute("data-configuration-model", "");
  input.dispatchEvent = (event) => current.emit(event.type, input);
  const toggle = new Element("", { "data-model-suggestions-toggle": "" }, picker);
  const popup = new Element("", { "data-model-suggestions": "" }, picker);
  const result = new Element(`model-discovery-${id}`, {}, popup);
  result.dataset.state = "unloaded";
  const status = new Element("", {}, result);
  const list = new Element(`${id}-configuration-models`, {}, result);
  form.queries["[data-model-picker]"] = picker;
  picker.queries = {
    "[data-configuration-model]": input,
    "[data-model-suggestions-toggle]": toggle,
    "[data-model-suggestions]": popup,
    "[data-model-suggestions-result]": result,
    "[data-model-suggestions-message]": status,
    "[data-configuration-models]": list,
  };
  const requests = [];
  current.context.htmx.trigger = (sourceElement, name) => {
    if (name !== "model-suggestions") return;
    const ctx = { sourceElement, target: result, response: { status: 200 }, text: `<div id="${result.id}"></div>` };
    requests.push(ctx);
    current.emit("htmx:before:request", current.document, ctx);
  };
  toggle.click = () => {
    current.emit("click", toggle);
    popup.showPopover();
    current.emit("toggle", popup, {}, { newState: "open" });
  };
  function complete(models = []) {
    const ctx = requests.at(-1);
    const event = current.emit("htmx:before:swap", current.document, ctx);
    assert.equal(event.prevented, false);
    const options = models.map((model, number) => {
      const option = new Element(`${id}-option-${number}`, { role: "option", "data-model-value": model });
      option.setAttribute("aria-selected", "false");
      return option;
    });
    list.replaceChildren(...options);
    result.dataset.state = "ready";
    current.emit("htmx:after:swap", current.document, ctx);
    current.emit("htmx:finally:request", current.document, ctx);
  }
  return { form, picker, input, toggle, popup, result, status, list, requests, complete };
}

test("model suggestions load lazily once and retain the manually entered model ID", () => {
  const current = page();
  const picker = modelPicker(current);
  assert.equal(picker.requests.length, 0);
  picker.toggle.click();
  picker.toggle.click();
  assert.equal(picker.requests.length, 1);
  picker.complete(["alpha", "beta"]);
  picker.toggle.click();
  assert.equal(picker.requests.length, 1);
  assert.equal(picker.input.value, "manual-model");
  assert.equal(picker.list.children.length, 2);
  assert.equal(picker.list.children.some((option) => option.hasAttribute("data-model-refresh")), false);
});

test("the editable model picker supports arrow selection without submitting the management form", () => {
  const current = page();
  const picker = modelPicker(current);
  picker.toggle.click();
  picker.complete(["alpha", "beta"]);
  picker.popup.hidePopover();
  current.emit("toggle", picker.popup, {}, { newState: "closed" });
  current.emit("keydown", picker.input, {}, { key: "ArrowDown" });
  current.emit("toggle", picker.popup, {}, { newState: "open" });
  current.emit("keydown", picker.input, {}, { key: "ArrowDown" });
  assert.equal(picker.input.getAttribute("aria-activedescendant"), picker.list.children[1].id);
  const event = current.emit("keydown", picker.input, {}, { key: "Enter" });
  assert.equal(event.prevented, true);
  assert.equal(picker.input.value, "beta");
  assert.equal(picker.popup.closed, true);
  assert.equal(current.document.activeElement, picker.input);
});

test("failed model fetching offers only an in-menu retry, without putting Refresh in the model ID", () => {
  const current = page();
  const picker = modelPicker(current);
  picker.toggle.click();
  current.emit("htmx:error", current.document, picker.requests[0]);
  current.emit("htmx:finally:request", current.document, picker.requests[0]);
  assert.equal(picker.result.dataset.state, "failed");
  assert.equal(picker.status.getAttribute("role"), "alert");
  assert.equal(picker.list.children.length, 1);
  assert.equal(picker.list.children[0].hasAttribute("data-model-refresh"), true);
  picker.toggle.click();
  assert.equal(picker.requests.length, 1);
  picker.input.value = "custom-after-error";
  current.emit("keydown", picker.input, {}, { key: "ArrowDown" });
  current.emit("keydown", picker.input, {}, { key: "Enter" });
  assert.equal(picker.requests.length, 2);
  assert.equal(picker.input.value, "custom-after-error");
  assert.equal(picker.list.children.length, 0);
  picker.complete(["recovered"]);
  assert.equal(picker.input.value, "custom-after-error");
  assert.equal(picker.list.children[0].getAttribute("data-model-value"), "recovered");
});

test("changing providers invalidates suggestions and ignores a late response from the old provider", () => {
  const current = page();
  const picker = modelPicker(current);
  picker.toggle.click();
  const old = picker.requests[0];
  const provider = new current.context.HTMLInputElement("provider_id", "different-provider", picker.form);
  provider.setAttribute("name", "provider_id");
  current.emit("change", provider);
  assert.equal(picker.result.dataset.state, "unloaded");
  assert.equal(current.emit("htmx:before:swap", current.document, old).prevented, true);
  picker.toggle.click();
  current.emit("htmx:finally:request", current.document, old);
  assert.equal(picker.result.dataset.state, "loading");
  picker.complete(["different-provider-model"]);
  assert.equal(picker.input.value, "manual-model");
  assert.equal(picker.list.children[0].getAttribute("data-model-value"), "different-provider-model");
});

test("an invalid model-discovery response becomes an explicit error with a retry option", () => {
  const current = page();
  const picker = modelPicker(current);
  picker.toggle.click();
  const ctx = picker.requests[0];
  ctx.text = "Unexpected response";
  assert.equal(current.emit("htmx:before:swap", current.document, ctx).prevented, true);
  assert.equal(picker.result.dataset.state, "failed");
  assert.equal(picker.list.children.length, 1);
  assert.equal(picker.input.value, "manual-model");
});

test("management views load, receive focus and close with Escape without a top Close button", () => {
  for (const route of ["ai-personas", "ai-providers", "ai-configurations", "ai-keys"]) {
    const current = page();
    const link = new current.context.Element("opener");
    link.href = `http://127.0.0.1:3000/${route}`;
    link.closest = (selector) => selector === "a[href]" ? link : null;
    current.context.location = { origin: "http://127.0.0.1:3000" };
    current.context.closeNavigation = () => {};
    let request;
    current.context.htmx.ajax = (method, url, options) => { request = { method, url, options }; };
    current.emit("click", link, {}, { button: 0 });
    assert.equal(request.method, "GET");
    assert.equal(request.url, `/${route}`);
    assert.equal(request.options.source, current.popover);
    assert.equal(request.options.target, current.content);
    assert.equal(current.document.activeElement, current.popover);
    current.emit("keydown", current.document, {}, { key: "Escape" });
    assert.equal(current.popover.closed, true);
    assert.equal(current.document.activeElement, link);
  }
});

for (const selectorTarget of [false, true]) {
  test(`Apply preserves both expanded rows with ${selectorTarget ? "a selector" : "an element"} HTMX target`, () => {
    const current = page();
    const before = current.list();
    before.rows[0].details.open = before.rows[1].details.open = true;
    before.rows[1].name.value = "Scholar edited";
    const ctx = { target: selectorTarget ? "#management-list" : before.root, response: { status: 200 } };
    current.emit("htmx:before:swap", current.document, ctx);
    const after = current.list(["Chronicler", "Scholar edited"]);
    current.emit("htmx:after:swap", current.document, ctx);
    assert.deepEqual(after.rows.map((r) => !!r.details.open), [true, true]);
    assert.equal(after.apply.disabled, true);
    assert.equal(current.document.activeElement, after.ok);
    assert.equal(current.popover.scrollTop, 73);
  });
}

test("collapsed drafts retain their fields, unsaved marker and batch values", () => {
  const current = page();
  const { root, rows, apply } = current.list();
  rows[1].name.value = "Retained edit";
  rows[1].details.open = false;
  current.emit("input", rows[1].name);
  assert.equal(rows[1].marker.hidden, false);
  assert.equal(apply.disabled, false);
  current.context.list = root;
  const draft = JSON.parse(vm.runInContext("JSON.stringify(managementDraft(list))", current.context));
  assert.deepEqual(draft.rows.map((r) => r.name), ["Chronicler", "Retained edit"]);
  assert.equal(rows[1].name.value, "Retained edit");
});

test("delete and Undo restore the saved row rather than abandoned edits", () => {
  const current = page();
  const { rows, apply } = current.list();
  const row = rows[0];
  row.name.value = "Abandoned edit";
  row.details.open = true;
  current.emit("click", row.deleteButton);
  assert.equal(row.details.hidden, true);
  assert.equal(row.deleted.hidden, false);
  assert.equal(row.item.dataset.deleted, "true");
  assert.equal(row.name.value, "Chronicler");
  assert.equal(current.document.activeElement, row.undo);
  current.emit("click", row.undo);
  assert.equal(row.name.value, "Chronicler");
  assert.equal(row.details.hidden, false);
  assert.equal(row.details.open, false);
  assert.equal(row.deleted.hidden, true);
  assert.equal(row.item.dataset.deleted, undefined);
  assert.equal(apply.disabled, true);
  assert.equal(current.document.activeElement, row.summary);
  assert.equal(current.confirms, 0);
});

test("discarding a new row removes it from the batch and returns focus to Add", () => {
  const current = page();
  const { root, rows, add, apply } = current.list();
  current.emit("click", add);
  current.emit("click", add);
  rows[2].name.value = "Abandoned new row";
  rows[3].name.value = "Retained new row";
  current.emit("click", rows[2].deleteButton);
  assert.equal(root.rows.length, 3);
  assert.equal(root.rows.includes(rows[2].item), false);
  assert.equal(current.document.activeElement, add);
  assert.equal(apply.disabled, false);
  current.context.list = root;
  const draft = JSON.parse(vm.runInContext("JSON.stringify(managementDraft(list))", current.context));
  assert.deepEqual(draft.rows.map((r) => r.name), ["Chronicler", "Scholar", "Retained new row"]);
  assert.equal(current.confirms, 0);
});

test("discarding the only new row leaves a clean list without a deletion to apply", () => {
  const current = page();
  const { root, rows, add, apply } = current.list([]);
  current.emit("click", add);
  current.emit("click", rows[0].deleteButton);
  assert.equal(root.rows.length, 0);
  assert.equal(apply.disabled, true);
  current.context.list = root;
  assert.equal(vm.runInContext("managementHasChanges(list)", current.context), false);
});

test("a failed Apply preserves edited fields and expansion and focuses the inline error", () => {
  const current = page();
  const { root, rows, error, apply } = current.list();
  rows[1].name.value = "Retained after failure";
  rows[0].details.open = rows[1].details.open = true;
  const ctx = { target: "#management-list", response: { status: 409 } };
  current.emit("htmx:before:swap", current.document, ctx);
  current.emit("htmx:after:swap", current.document, ctx);
  assert.equal(current.ids.get("management-list"), root);
  assert.equal(rows[1].name.value, "Retained after failure");
  assert.deepEqual(rows.slice(0, 2).map((r) => r.details.open), [true, true]);
  assert.equal(current.document.activeElement, error);
  assert.equal(apply.disabled, false);
});

test("Apply retains nested disclosure state even when its row is collapsed", () => {
  const current = page();
  const before = current.list();
  const nested = new current.context.Element();
  nested.open = true;
  before.rows[0].item.disclosures.push(nested);
  const ctx = { target: "#management-list", response: { status: 200 } };
  current.emit("htmx:before:swap", current.document, ctx);
  const after = current.list();
  const replacement = new current.context.Element();
  after.rows[0].item.disclosures.push(replacement);
  current.emit("htmx:after:swap", current.document, ctx);
  assert.equal(after.rows[0].details.open, false);
  assert.equal(replacement.open, true);
});

test("a newly created row retains expansion after receiving its saved ID", () => {
  const current = page();
  const before = current.list();
  current.emit("click", before.add);
  before.rows[2].name.value = "New Persona";
  before.rows[2].details.open = true;
  const ctx = { target: "#management-list", response: { status: 200 } };
  current.emit("htmx:before:swap", current.document, ctx);
  const after = current.list(["Chronicler", "Scholar", "New Persona"]);
  current.emit("htmx:after:swap", current.document, ctx);
  assert.deepEqual(after.rows.map((r) => r.details.open), [false, false, true]);
});

test("choosing a provider preset marks the filled draft as unsaved, or displays its load error", async () => {
  for (const fail of [false, true]) {
    const current = page();
    const { rows, apply, add } = current.list();
    current.emit("click", add);
    const form = rows[2].form;
    form.setAttribute("data-configuration-form", "");
    const method = new current.context.HTMLInputElement("interaction_method", "OpenAI", form);
    const url = new current.context.HTMLInputElement("url", "", form);
    const discoveryUrl = new current.context.HTMLInputElement("discovery_url", "", form);
    const discoveryProtocol = new current.context.HTMLInputElement("discovery_protocol", "", form);
    const notes = new current.context.HTMLInputElement("notes", "", form);
    form.elements.push(method, url, discoveryUrl, discoveryProtocol, notes);
    const status = new current.context.Element();
    form.queries = {
      "[name=name]": rows[2].name, "[name=url]": url, "[data-configuration-method]": method,
      "[name=discovery_url]": discoveryUrl, "[name=discovery_protocol]": discoveryProtocol,
      "[name=notes]": notes, '[role="alert"], [role="status"]': status,
    };
    const preset = new current.context.Element("", { "data-configuration-preset": "" }, form);
    preset.value = "Example";
    current.context.fetch = async () => {
      if (fail) throw new Error("Offline");
      return { ok: true, json: async () => [
        {
          name: "Example", notes: "Example notes", adapter_kind: "Anthropic",
          api_url: "https://example.com/", discovery_url: "https://example.com/v1/models",
          discovery_protocol: "Anthropic",
        },
        {
          name: "Example Default", notes: "", adapter_kind: "OpenAI",
          api_url: "https://api.example.com/v1/", discovery_url: "", discovery_protocol: "",
        },
      ] };
    };
    const event = current.emit("change", preset);
    await Promise.all(event.pending);
    if (fail) {
      assert.match(status.textContent, /could not load.*presets/i);
      assert.equal(rows[2].name.value, "new 1");
    } else {
      assert.equal(rows[2].name.value, "Example");
      assert.equal(method.value, "Anthropic");
      assert.equal(url.value, "https://example.com/");
      assert.equal(discoveryUrl.value, "https://example.com/v1/models");
      assert.equal(discoveryProtocol.value, "Anthropic");
      assert.equal(notes.value, "Example notes");
      assert.equal(apply.disabled, false);
      assert.equal(rows[2].marker.hidden, false);
      preset.value = "Example Default";
      await Promise.all(current.emit("change", preset).pending);
      assert.equal(rows[2].name.value, "Example Default");
      assert.equal(method.value, "OpenAI");
      assert.equal(url.value, "https://api.example.com/v1/");
      assert.equal(discoveryUrl.value, "");
      assert.equal(discoveryProtocol.value, "");
      assert.equal(notes.value, "");
      preset.value = "Example";
      await Promise.all(current.emit("change", preset).pending);
      preset.value = "custom";
      await Promise.all(current.emit("change", preset).pending);
      assert.equal(rows[2].name.value, "Example");
      assert.equal(url.value, "https://example.com/");
      assert.equal(discoveryUrl.value, "https://example.com/v1/models");
      assert.equal(discoveryProtocol.value, "Anthropic");
      assert.equal(notes.value, "Example notes");
    }
  }
});

test("unassigned API key checkboxes control the toggle-all and Delete button", () => {
  const current = page();
  const section = new current.context.Element("unassigned-api-keys", { "data-unassigned-keys": "" });
  const deleteButton = new current.context.Element("", { "data-unassigned-delete": "" }, section);
  deleteButton.disabled = true;
  const toggleAll = new current.context.HTMLInputElement("", "", section);
  toggleAll.setAttribute("data-unassigned-toggle-all", "");
  toggleAll.checked = false;
  const first = new current.context.HTMLInputElement("id", "first", section);
  first.setAttribute("data-unassigned-key", "");
  first.checked = false;
  const second = new current.context.HTMLInputElement("id", "second", section);
  second.setAttribute("data-unassigned-key", "");
  second.checked = false;
  section.queries = {
    "[data-unassigned-toggle-all]": toggleAll,
    "[data-unassigned-delete]": deleteButton,
  };
  current.emit("change", first);
  assert.equal(deleteButton.disabled, true);
  first.checked = true;
  current.emit("change", first);
  assert.equal(deleteButton.disabled, false);
  assert.equal(toggleAll.checked, false);
  assert.equal(toggleAll.indeterminate, true);
  second.checked = true;
  current.emit("change", second);
  assert.equal(toggleAll.checked, true);
  assert.equal(toggleAll.indeterminate, false);
  toggleAll.checked = false;
  current.emit("change", toggleAll);
  assert.equal(first.checked, false);
  assert.equal(second.checked, false);
  assert.equal(deleteButton.disabled, true);
  toggleAll.checked = true;
  current.emit("change", toggleAll);
  assert.equal(first.checked, true);
  assert.equal(second.checked, true);
  assert.equal(deleteButton.disabled, false);
});

test("a failed key listing displays its explicit error view instead of suppressing it", () => {
  const current = page();
  const event = current.emit("htmx:before:swap", current.popover, {
    sourceElement: current.popover, target: current.content, response: { status: 503 },
    select: "#api-keys", text: '<section id="api-keys"><p role="alert">Vault unavailable</p></section>',
  });
  assert.equal(event.prevented, false);
});

test("the add button creates multiple expanded, named drafts with independent accessible controls", () => {
  const current = page();
  const { root, rows, add } = current.list([]);
  current.emit("click", add);
  current.emit("click", add);
  assert.deepEqual(rows.map((r) => r.name.value), ["new 1", "new 2"]);
  assert.deepEqual(rows.map((r) => r.details.open), [true, true]);
  assert.equal(current.document.activeElement, rows[1].name);
  assert.equal(rows[1].name.selected, true);
  assert.notEqual(rows[0].name.id, rows[1].name.id);
  for (const row of rows) {
    assert.equal(row.label.getAttribute("for"), row.name.id);
    assert.equal(row.helpButton.getAttribute("popovertarget"), row.help.id);
    assert.equal(row.form.elements[1].getAttribute("aria-describedby"), `management-error ${row.help.id}`);
    assert.equal(row.item.processed, true);
    const number = row.form.elements.namedItem("draft_number").value;
    assert.equal(row.discovery.id, `model-discovery-new-${number}`);
    assert.equal(row.refresh.getAttribute("hx-target"), `#${row.discovery.id}`);
  }
  rows[0].name.value = "Renamed";
  current.emit("input", rows[0].name);
  assert.equal(rows[0].item.querySelector("[data-row-label]").textContent, "Renamed");
  current.context.list = root;
  const draft = JSON.parse(vm.runInContext("JSON.stringify(managementDraft(list))", current.context));
  assert.deepEqual(draft.rows.map((r) => r.name), ["Renamed", "new 2"]);
});

test("duplicating again creates another draft without replacing an earlier copy", () => {
  const current = page();
  const { rows } = current.list();
  const duplicate = new current.context.Element("", { "data-duplicate-profile": "" }, rows[0].form);
  current.emit("click", duplicate);
  rows[2].name.value = "First edited copy";
  current.emit("click", duplicate);
  assert.deepEqual(rows.slice(2).map((r) => r.name.value), ["First edited copy", "Chronicler (copy)"]);
  assert.equal(current.confirms, 0);
});

test("duplicating a Persona copies its name and instructions into a new draft", () => {
  const current = page();
  const { rows } = current.list();
  const duplicate = new current.context.Element("", { "data-duplicate-persona": "" }, rows[0].form);
  current.emit("click", duplicate);
  assert.equal(rows[2].name.value, "Chronicler (copy)");
  assert.equal(rows[2].form.elements.namedItem("persona_text").value, "Chronicler instructions");
  assert.equal(rows[2].details.open, true);
});

test("default names skip existing names without reusing a draft's control IDs", () => {
  const current = page();
  const { rows, add } = current.list(["NEW 1"]);
  current.emit("click", add);
  rows[1].name.value = "Renamed";
  current.emit("click", add);
  assert.deepEqual(rows.map((r) => r.name.value), ["NEW 1", "Renamed", "new 3"]);
});

test("a failed save does not mix up expansion of drafts with duplicate names", () => {
  const current = page();
  const { rows, add } = current.list([]);
  current.emit("click", add);
  current.emit("click", add);
  rows[0].name.value = rows[1].name.value = "Duplicate";
  rows[0].details.open = false;
  const ctx = { target: "#management-list", response: { status: 409 } };
  current.emit("htmx:before:swap", current.document, ctx);
  current.emit("htmx:after:swap", current.document, ctx);
  assert.deepEqual(rows.map((r) => r.details.open), [false, true]);
});

test("clean OK closes without submitting a write", () => {
  const current = page();
  const { save } = current.list();
  const event = current.emit("submit", save);
  assert.equal(event.prevented, true);
  assert.equal(current.popover.closed, true);
});

test("edited OK submits the whole draft and closes only after a confirmed save", () => {
  const current = page();
  const before = current.list();
  before.rows[1].name.value = "Scholar edited";
  const event = current.emit("submit", before.save);
  assert.equal(event.prevented, false);
  assert.deepEqual(JSON.parse(before.draft.value).rows.map((r) => r.name), ["Chronicler", "Scholar edited"]);
  const ctx = { sourceElement: before.save, target: "#management-list", response: { status: 200 } };
  current.emit("htmx:before:request", before.save, ctx);
  current.emit("htmx:before:swap", current.document, ctx);
  const after = current.list(["Chronicler", "Scholar edited"]);
  after.root.dataset.close = "true";
  current.emit("htmx:after:swap", current.document, ctx);
  assert.equal(!!current.popover.closed, false);
  current.emit("htmx:finally:request", current.document, ctx);
  assert.equal(current.popover.closed, true);
});

test("provider confirmation checkboxes appear only when their guard changed", () => {
  const current = page();
  const Element = current.context.Element;
  const list = current.list([]);
  const item = new Element("", { "data-draft-row": "", "data-provider-profiles": "2" }, list.root);
  item.dataset = {
    id: "p1", rowName: "Provider", providerProfiles: "2",
    connectionMethod: "OpenAI", connectionUrl: "https://api.example.com/",
    discoveryUrl: "https://disc.example.com/models", discoveryProtocol: "",
  };
  const form = new Element("", { "data-draft-form": "" }, item);
  const name = new current.context.HTMLInputElement("name", "Provider", form);
  const method = new current.context.HTMLInputElement("interaction_method", "OpenAI", form);
  const url = new current.context.HTMLInputElement("url", "https://api.example.com/", form);
  const discoveryUrl = new current.context.HTMLInputElement("discovery_url", "https://disc.example.com/models", form);
  const protocol = new current.context.HTMLInputElement("discovery_protocol", "", form);
  form.elements = [name, method, url, discoveryUrl, protocol];
  form.elements.namedItem = (name) => form.elements.find((control) => control.name === name) || null;
  const connection = new Element("", { name: "confirm_connection_change" }, form);
  const external = new Element("", { name: "confirm_external" }, form);
  const shared = new Element("", { name: "confirm_shared" }, form);
  form.queries = {
    '[name="confirm_connection_change"]': connection,
    '[name="confirm_external"]': external,
    '[name="confirm_shared"]': shared,
  };
  item.queries = {
    form,
    "[data-row-label]": new Element(),
    "[data-dirty-marker]": new Element(),
  };
  list.root.rows = [item];

  current.context.updateManagementDrafts();
  // Saved connection unchanged: connection confirmation hidden; different-origin
  // discovery is visible; discovery unchanged on a shared provider: hidden.
  assert.equal(connection.hidden, true);
  assert.equal(external.hidden, false);
  assert.equal(shared.hidden, true);

  url.value = "https://other.example/";
  discoveryUrl.value = "https://disc.example.com/models?extra=1";
  current.emit("input", url);
  assert.equal(connection.hidden, false);
  assert.equal(shared.hidden, false);

  discoveryUrl.value = "";
  current.emit("input", url);
  assert.equal(external.hidden, true);
});

test("popovers only set display while open, so closed ones stay hidden", () => {
  const css = fs.readFileSync(path.join(__dirname, "../../src/web/static/style.css"), "utf8")
    .replace(/\/\*[\s\S]*?\*\//g, "");
  const popover = /\.(management|fortress-settings|global-settings)-popover(?![\w-])(?!:popover-open)[^\s>+~]*$/;
  for (const [, selectors, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (!/(^|;)\s*display\s*:/.test(body)) continue;
    for (const selector of selectors.split(",")) {
      assert.doesNotMatch(selector.trim(), popover);
    }
  }
});
