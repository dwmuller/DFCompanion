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
    querySelectorAll: (selector) => selector === "[data-management-list]"
      ? [...ids.values()].filter((element) => element.hasAttribute("data-management-list")) :
      selector === "[data-key-fact]" ? document.keyFacts ?? [] : [],
    dispatchEvent() {},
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
    toggleAttribute(name, on) { if (on) this.attributes[name] = ""; else delete this.attributes[name]; }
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
  const panel = new Element("", { "data-page": "personas" });
  const status = new Element();
  panel.queries["[data-collection-status]"] = status;
  const content = new Element("settings-personas", { "data-collection": "personas" }, panel);
  content.dataset = { collection: "personas", url: "/ai-personas" };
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
          querySelector: (selector) => text.includes(selector.slice(1, -1)) ? {} : null,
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
    form.elements = [new Input("name", name, details), new Input("persona_text", `${name} instructions`, details)];
    form.elements.namedItem = (name) => form.elements.find((control) => control.name === name) || null;
    form.elements[0].id = `persona-name-${id || "new"}`;
    const label = new Element("", { for: form.elements[0].id }, form);
    const help = new Element(`persona-help-${id || "new"}`, {}, form);
    const helpButton = new Element("", { popovertarget: help.id }, form);
    form.elements[1].setAttribute("aria-describedby", `management-error-personas ${help.id}`);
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
    item.disclosures = [details];
    item.queries = {
      form, '[name="name"]': form.elements[0], "[data-deleted-row]": deleted,
    };
    const fixture = {
      item, details, form, deleted, undo,
      deleteButton: new Element("", { "data-stage-delete": "" }, form),
      name: form.elements[0], label, help, helpButton, discovery, refresh,
    };
    item.fixture = fixture;
    return fixture;
  }
  function editors(names) {
    const root = new Element("management-personas", { "data-management-list": "", "data-revision": "1" }, content);
    root.dataset = { managementKind: "personas", baseline: "saved baseline", revision: "1" };
    const rows = names.map((name, i) => row(root, `persona-${i}`, name));
    root.rows = rows.map((r) => r.item);
    const template = new Element();
    template.content = { firstElementChild: { cloneNode: () => row(root, "", "").item } };
    const container = new Element();
    container.append = (item) => { root.rows.push(item); rows.push(item.fixture); };
    const add = new Element("", { "data-management-add": "" }, root);
    const error = new Element("management-error-personas", { "data-management-error": "" }, root);
    root.queries = {
      "[data-management-error], [data-key-error]": error,
      "[data-new-row]": template,
      ".management-rows": container,
      "[data-management-add]": add,
    };
    const save = new Element("", { "data-management-save": "" }, root);
    const draft = { value: "" };
    save.elements = { namedItem: () => draft };
    save.requestSubmit = () => { save.submitted = true; };
    root.queries["[data-management-save]"] = save;
    content.queries["[data-management-list]"] = content.queries["[data-revision]"] = root;
    return { root, rows, error, save, draft, add };
  }
  // A list of items beside their editors.
  function list(names = ["Chronicler", "Scholar"]) {
    const current = editors(names);
    const { root, rows } = current;
    const options = [];
    const itemList = new Element("", { role: "tablist", "data-item-list": "" }, root);
    itemList.querySelectorAll = () => options;
    itemList.append = (button) => options.push(button);
    function option(id, fixture) {
      const button = new Element(`personas-option-${id}`, { role: "tab", "data-item-option": "", "aria-controls": `personas-item-${id}` }, itemList);
      button.click = () => emit("click", button);
      button.queries = {
        "[data-row-label]": new Element("", {}, button),
        "[data-dirty-marker]": new Element("", {}, button),
        "[data-option-deleted]": new Element("", {}, button),
      };
      button.remove = () => { options.splice(options.indexOf(button), 1); };
      fixture.marker = button.queries["[data-dirty-marker]"];
      return button;
    }
    rows.forEach((fixture, i) => {
      fixture.item.id = `personas-item-persona-${i}`;
      ids.set(fixture.item.id, fixture.item);
      fixture.item.hidden = i > 0;
      options.push(option(`persona-${i}`, fixture));
    });
    const newRow = root.queries["[data-new-row]"].content.firstElementChild;
    const cloneRow = newRow.cloneNode;
    let added;
    newRow.cloneNode = () => {
      const item = Object.assign(cloneRow(), { id: "personas-item-new" });
      added = item.fixture;
      return item;
    };
    root.queries["[data-new-option]"] = { content: { firstElementChild: { cloneNode: () => option("new", added) } } };
    root.queries["[data-item-list]"] = itemList;
    const querySelector = root.querySelector;
    root.querySelector = function (selector) {
      const id = selector.match(/^\[data-item-option\]\[aria-controls="(.*)"\]$/)?.[1];
      return id ? options.find((button) => button.getAttribute("aria-controls") === id) || null : querySelector.call(this, selector);
    };
    return Object.assign(current, {
      options,
      shown: () => rows.filter((row) => root.rows.includes(row.item) && !row.item.hidden).map((row) => row.name.value),
      current: () => options.filter((button) => button.getAttribute("aria-selected") === "true").length,
    });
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
  const dirty = () => context.collectionHasDrafts("personas");
  return { document, ids, context, content, status, list, emit, dirty, get confirms() { return confirms; } };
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

const personaSwap = (current, before, response = { status: 200 }) =>
  ({ sourceElement: before.save, target: before.root, response });

test("saving keeps open sections open", () => {
  const current = page();
  const before = current.list();
  before.rows[0].details.open = before.rows[1].details.open = true;
  const ctx = personaSwap(current, before);
  current.emit("htmx:before:swap", current.document, ctx);
  const after = current.list(["Chronicler", "Scholar edited"]);
  current.emit("htmx:after:swap", current.document, ctx);
  assert.deepEqual(after.rows.map((r) => !!r.details.open), [true, true]);
  assert.equal(current.dirty(), false);
});

test("a changed list loads again only while it has no edits", async () => {
  const current = page();
  const requests = [];
  current.context.htmx.ajax = (...request) => requests.push(request);
  const { root, rows } = current.list();
  root.isConnected = true;
  current.context.refreshCollections({ personas: "1" });
  assert.equal(requests.length, 0);
  current.context.refreshCollections({ personas: "2" });
  assert.equal(requests.length, 1);
  assert.equal(requests[0][1], "/ai-personas");

  rows[0].name.value = "Edited";
  const fresh = { dataset: { baseline: "newer baseline", revision: "2" } };
  current.context.fetch = async () => ({ ok: true, text: async () => "" });
  current.context.DOMParser = class {
    parseFromString() { return { querySelector: () => fresh }; }
  };
  current.context.refreshCollections({ personas: "2" });
  await new Promise(setImmediate);
  assert.equal(requests.length, 1);
  assert.match(current.status.textContent, /changed elsewhere/);
});

for (const [change, saved, added] of [
  ["added", [{ id: "a" }, { id: "b" }], ["b"]],
  ["changed", [{ id: "a", name: "Renamed" }, { id: "b" }], null],
  ["deleted", [{ id: "b" }], null],
]) {
  test(`a provider ${change} elsewhere ${added ? "joins an edited list" : "conflicts with an edited list"}`, async () => {
    const current = page();
    const { context, status } = current;
    const root = new context.Element("", { "data-revision": "1" });
    root.dataset = { baseline: JSON.stringify([{ id: "a" }]), revision: "1" };
    root.isConnected = true;
    const element = new context.Element("settings-providers", {}, current.content.parentElement);
    element.dataset = { url: "/ai-providers" };
    const fresh = { dataset: { baseline: JSON.stringify(saved), revision: "2" } };
    context.fetch = async () => ({ ok: true, text: async () => "" });
    context.DOMParser = class { parseFromString() { return { querySelector: () => fresh }; } };
    const adopted = [];
    context.adoptAddedProviders = () => adopted.push("added");
    context.adoptProfileCounts = () => adopted.push("counts");
    await context.adoptOutsideChanges("providers", root, {});
    assert.deepEqual(adopted, added ? ["added", "counts"] : []);
    assert.equal(root.dataset.revision, added ? "2" : "1");
    if (added) assert.equal(status.textContent, "");
    else assert.match(status.textContent, /changed elsewhere/);

  });
}

test("a refresh that arrives after an edit began is dropped", () => {
  const current = page();
  const { root, rows } = current.list();
  current.content.dataset.refresh = "quiet";
  const ctx = { sourceElement: current.content, target: root, response: { status: 200 } };
  assert.equal(current.emit("htmx:before:swap", current.document, ctx).prevented, false);
  rows[0].name.value = "Edited";
  assert.equal(current.emit("htmx:before:swap", current.document, ctx).prevented, true);
  current.content.dataset.refresh = "forced";
  assert.equal(current.emit("htmx:before:swap", current.document, ctx).prevented, false);
});

for (const status of [200, 409]) {
  test(`saving sends the whole draft and reports ${status === 200 ? "success" : "failure"}`, async () => {
    const current = page();
    const before = current.list();
    before.rows[1].name.value = "Scholar edited";
    const saved = current.context.saveCollection("personas");
    assert.equal(before.save.submitted, true);
    assert.deepEqual(JSON.parse(before.draft.value).rows.map((r) => r.name), ["Chronicler", "Scholar edited"]);
    assert.equal(current.context.collectionIsSaving(), true);
    const ctx = personaSwap(current, before, { status });
    before.save.setAttribute = () => {};
    current.emit("htmx:before:request", current.document, ctx);
    // htmx points the request at the new form once the saved list is shown.
    if (status === 200) ctx.sourceElement = current.list().save;
    current.emit("htmx:finally:request", current.document, ctx);
    assert.equal(await saved, status === 200);
    assert.equal(current.context.collectionIsSaving(), false);
  });
}

test("choosing another item shows its editor and keeps the edits of the first", () => {
  const current = page();
  const { rows, options, shown, current: marked } = current.list();
  rows[0].name.value = "Edited";
  current.emit("input", rows[0].name);
  current.emit("click", options[1]);
  assert.deepEqual(shown(), ["Scholar"]);
  assert.equal(marked(), 1);
  assert.equal(rows[0].name.value, "Edited");
  assert.equal(options[0].querySelector("[data-row-label]").textContent, "Edited");
  assert.equal(options[0].querySelector("[data-dirty-marker]").hidden, false);
  assert.equal(options[1].querySelector("[data-dirty-marker]").hidden, true);
});

test("a profile's line in the list follows its provider and model ID", () => {
  const current = page();
  const { rows, options } = current.list(["Saved", "New"]);
  const summaries = options.map((option) => {
    const summary = new current.context.Element("", {}, option);
    option.queries["[data-item-summary]"] = summary;
    return summary;
  });
  const fields = rows.map(({ form }) => {
    const model = new current.context.HTMLInputElement("model_id", "small-model", form);
    const provider = new current.context.HTMLInputElement("provider_id", "", form);
    const namedItem = form.elements.namedItem.bind(form.elements);
    form.elements.namedItem = (name) => ({ model_id: model, provider_id: provider })[name] ?? namedItem(name);
    return { model, provider };
  });
  rows[0].item.dataset.providerLabel = "OpenRouter";
  fields[1].provider.selectedOptions = [{ value: "", dataset: {}, textContent: "Choose a provider" }];
  current.emit("input", fields[0].model);
  assert.deepEqual(summaries.map((summary) => summary.textContent), ["OpenRouter · small-model", "small-model"]);
  fields[0].model.value = "large-model";
  const facts = new current.context.Element("", {}, rows[1].item);
  const parts = facts.queries = {
    "[data-item-link]": new current.context.Element(),
    "[data-key-fact]": new current.context.Element(),
  };
  rows[1].item.queries["[data-provider-facts]"] = facts;
  rows[1].item.dataset.id = "";
  current.emit("input", fields[1].model);
  assert.equal(facts.hidden, true);
  fields[1].provider.selectedOptions = [
    { value: "p2", dataset: { name: "DeepSeek", methodLabel: "Chat" }, textContent: "DeepSeek — Chat" }];
  current.emit("change", fields[1].provider);
  assert.equal(facts.hidden, false);
  assert.equal(parts["[data-item-link]"].textContent, "View DeepSeek");
  assert.equal(parts["[data-item-link]"].dataset.itemId, "p2");
  assert.equal(parts["[data-key-fact]"].dataset.keyFact, "p2");
  assert.deepEqual(summaries.map((summary) => summary.textContent),
    ["OpenRouter · large-model", "DeepSeek · small-model"]);
  current.emit("click", rows[0].deleteButton);
  assert.equal(summaries[0].hidden, true);
  assert.equal(summaries[1].hidden, false);
});

test("Revert resets one item, after asking, and is enabled only when it has edits", () => {
  const current = page();
  const { rows } = current.list();
  const revert = new current.context.Element("", { "data-revert-item": "" }, rows[0].form);
  rows[0].item.queries["[data-revert-item]"] = revert;
  rows[0].name.value = "Edited";
  rows[1].name.value = "Also edited";
  current.emit("input", rows[0].name);
  assert.equal(revert.disabled, false);
  current.context.window.confirm = () => false;
  current.emit("click", revert);
  assert.equal(rows[0].name.value, "Edited");
  current.context.window.confirm = () => true;
  current.emit("click", revert);
  assert.equal(rows[0].name.value, "Chronicler");
  assert.equal(rows[1].name.value, "Also edited");
  assert.equal(revert.disabled, true);
  assert.equal(current.document.activeElement, rows[0].name);
});

test("duplicating a provider copies its connection but not its approvals", () => {
  const current = page();
  const template = current.list(["OpenRouter"]);
  const source = template.rows[0].form;
  const Input = current.context.HTMLInputElement;
  const fields = (form, values) => {
    for (const [name, value] of Object.entries(values)) form.elements.push(new Input(name, value, form));
  };
  fields(source, { url: "https://openrouter.ai/api/v1/", confirm_external: "yes" });
  const newRow = template.root.queries["[data-new-row]"].content.firstElementChild;
  const clone = newRow.cloneNode;
  newRow.cloneNode = () => {
    const item = clone();
    fields(item.fixture.form, { url: "", confirm_external: "no" });
    return item;
  };
  const duplicate = new current.context.Element("", { "data-duplicate-provider": "" }, source);
  current.emit("click", duplicate);
  const copy = template.rows[1].form.elements;
  assert.equal(copy.namedItem("name").value, "OpenRouter (copy)");
  assert.equal(copy.namedItem("url").value, "https://openrouter.ai/api/v1/");
  assert.equal(copy.namedItem("confirm_external").value, "no");
});

test("the list is one Tab stop and its arrow keys choose an item", () => {
  const current = page();
  const { options, shown } = current.list(["A", "B", "C"]);
  const press = (key, modifiers = {}) =>
    current.emit("keydown", current.document.activeElement, {}, { key, ...modifiers });
  options[0].focus();
  for (const [key, expected] of [["ArrowDown", 1], ["End", 2], ["ArrowDown", 2], ["ArrowUp", 1], ["Home", 0], ["ArrowUp", 0]]) {
    assert.equal(press(key).prevented, true);
    assert.deepEqual(shown(), [["A", "B", "C"][expected]], key);
    assert.equal(current.document.activeElement, options[expected]);
    assert.deepEqual(options.map((option) => option.getAttribute("tabindex")),
      options.map((_, index) => index === expected ? "0" : "-1"));
  }
  assert.equal(press("Tab").prevented, false);
  assert.equal(press("ArrowDown", { altKey: true }).prevented, false);
  assert.deepEqual(shown(), ["A"]);
});

test("adding an item selects it, and discarding it returns to a neighbor", () => {
  const current = page();
  const { rows, options, shown, add } = current.list();
  current.emit("click", add);
  assert.deepEqual(shown(), ["new 1"]);
  assert.equal(options[2].getAttribute("aria-controls"), "personas-item-new-1");
  assert.equal(options[2].id, "personas-option-new-1");
  assert.equal(current.document.activeElement, rows[2].name);
  current.emit("click", rows[2].deleteButton);
  assert.equal(options.length, 2);
  assert.deepEqual(shown(), ["Scholar"]);
  assert.equal(current.dirty(), false);
});

test("a deleted item stays in the list, marked, until Undo", () => {
  const current = page();
  const { rows, options } = current.list();
  rows[0].name.value = "Scholar";
  current.emit("input", rows[0].name);
  current.emit("click", rows[0].deleteButton);
  assert.equal(options[0].querySelector("[data-row-label]").textContent, "Chronicler");
  assert.equal(rows[0].form.hidden, true);
  assert.equal(rows[0].deleted.hidden, false);
  assert.equal(options[0].querySelector("[data-option-deleted]").hidden, false);
  assert.equal(current.dirty(), true);
  current.emit("click", rows[0].undo);
  assert.equal(rows[0].form.hidden, false);
  assert.equal(options[0].querySelector("[data-option-deleted]").hidden, true);
  assert.equal(current.document.activeElement, rows[0].name);
  assert.equal(current.dirty(), false);
});

test("saving keeps the same item selected, or its neighbor if it was deleted", () => {
  for (const [choose, after, expected] of [
    [(list) => list.options[1], ["Chronicler", "Scholar"], "Scholar"],
    [(list) => list.rows[1].deleteButton, ["Chronicler"], "Chronicler"],
  ]) {
    const current = page();
    const before = current.list();
    current.emit("click", before.options[1]);
    current.emit("click", choose(before));
    const ctx = personaSwap(current, before);
    current.emit("htmx:before:swap", current.document, ctx);
    const saved = current.list(after);
    current.emit("htmx:after:swap", current.document, ctx);
    assert.deepEqual(saved.shown(), [expected]);
  }
});

test("deleting several items selects the next one that remains", () => {
  const current = page();
  const before = current.list(["A", "B", "C", "D", "E"]);
  for (const index of [0, 1, 2]) {
    current.emit("click", before.options[index]);
    current.emit("click", before.rows[index].deleteButton);
  }
  const ctx = personaSwap(current, before);
  current.emit("htmx:before:swap", current.document, ctx);
  const saved = current.list(["D", "E"]);
  saved.rows[0].item.dataset.id = "persona-3";
  saved.rows[1].item.dataset.id = "persona-4";
  let scrolled = false;
  saved.options[0].scrollIntoView = () => { scrolled = true; };
  current.emit("htmx:after:swap", current.document, ctx);
  assert.deepEqual(saved.shown(), ["D"]);
  assert.equal(scrolled, true);
});

test("a saved new item stays selected under its saved ID", () => {
  const current = page();
  const before = current.list();
  current.emit("click", before.add);
  before.rows[2].name.value = "Annalist";
  const ctx = personaSwap(current, before);
  current.emit("htmx:before:swap", current.document, ctx);
  const saved = current.list(["Annalist", "Chronicler", "Scholar"]);
  current.emit("htmx:after:swap", current.document, ctx);
  assert.deepEqual(saved.shown(), ["Annalist"]);
});

test("an invalid item that is not shown is selected instead of being sent", async () => {
  const current = page();
  const { rows, save, shown } = current.list();
  rows[1].form.checkValidity = () => false;
  assert.equal(await current.context.saveCollection("personas"), false);
  assert.deepEqual(shown(), ["Scholar"]);
  assert.equal(rows[1].form.reported, true);
  assert.equal(save.submitted, undefined);
});

test("drafts that are not shown retain their fields, unsaved marker and batch values", () => {
  const current = page();
  const { root, rows } = current.list();
  rows[1].name.value = "Retained edit";
  current.emit("input", rows[1].name);
  assert.equal(rows[1].marker.hidden, false);
  assert.equal(current.dirty(), true);
  current.context.list = root;
  const draft = JSON.parse(vm.runInContext("JSON.stringify(managementDraft(list))", current.context));
  assert.deepEqual(draft.rows.map((r) => r.name), ["Chronicler", "Retained edit"]);
  assert.equal(rows[1].name.value, "Retained edit");
});

test("delete and Undo restore the saved row rather than abandoned edits", () => {
  const current = page();
  const { rows } = current.list();
  const row = rows[0];
  row.name.value = "Abandoned edit";
  current.emit("click", row.deleteButton);
  assert.equal(row.form.hidden, true);
  assert.equal(row.deleted.hidden, false);
  assert.equal(row.item.dataset.deleted, "true");
  assert.equal(row.name.value, "Chronicler");
  assert.equal(current.document.activeElement, row.undo);
  current.emit("click", row.undo);
  assert.equal(row.name.value, "Chronicler");
  assert.equal(row.form.hidden, false);
  assert.equal(row.deleted.hidden, true);
  assert.equal(row.item.dataset.deleted, undefined);
  assert.equal(current.dirty(), false);
  assert.equal(current.document.activeElement, row.name);
  assert.equal(current.confirms, 0);
});

test("discarding a new row removes it from the batch and returns focus to Add", () => {
  const current = page();
  const { root, rows, add } = current.list();
  current.emit("click", add);
  current.emit("click", add);
  rows[2].name.value = "Abandoned new row";
  rows[3].name.value = "Retained new row";
  current.emit("click", rows[2].deleteButton);
  assert.equal(root.rows.length, 3);
  assert.equal(root.rows.includes(rows[2].item), false);
  assert.equal(current.document.activeElement, add);
  assert.equal(current.dirty(), true);
  current.context.list = root;
  const draft = JSON.parse(vm.runInContext("JSON.stringify(managementDraft(list))", current.context));
  assert.deepEqual(draft.rows.map((r) => r.name), ["Chronicler", "Scholar", "Retained new row"]);
  assert.equal(current.confirms, 0);
});

test("discarding the only new row leaves a clean list without a deletion to apply", () => {
  const current = page();
  const { root, rows, add } = current.list([]);
  current.emit("click", add);
  current.emit("click", rows[0].deleteButton);
  assert.equal(root.rows.length, 0);
  assert.equal(current.dirty(), false);
  current.context.list = root;
  assert.equal(vm.runInContext("managementHasChanges(list)", current.context), false);
});

test("a failed Apply preserves edited fields and expansion and focuses the inline error", () => {
  const current = page();
  const { root, rows, error } = current.list();
  rows[1].name.value = "Retained after failure";
  rows[0].details.open = rows[1].details.open = true;
  const ctx = { target: "#management-personas", response: { status: 409 } };
  current.emit("htmx:before:swap", current.document, ctx);
  current.emit("htmx:after:swap", current.document, ctx);
  assert.equal(current.ids.get("management-personas"), root);
  assert.equal(rows[1].name.value, "Retained after failure");
  assert.deepEqual(rows.slice(0, 2).map((r) => r.details.open), [true, true]);
  assert.equal(current.document.activeElement, error);
  assert.equal(current.dirty(), true);
});

test("Apply retains nested disclosure state even when its row is collapsed", () => {
  const current = page();
  const before = current.list();
  const nested = new current.context.Element();
  nested.open = true;
  before.rows[0].item.disclosures.push(nested);
  const ctx = { target: "#management-personas", response: { status: 200 } };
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
  const ctx = { target: "#management-personas", response: { status: 200 } };
  current.emit("htmx:before:swap", current.document, ctx);
  const after = current.list(["Chronicler", "Scholar", "New Persona"]);
  current.emit("htmx:after:swap", current.document, ctx);
  assert.deepEqual(after.rows.map((r) => r.details.open), [false, false, true]);
});

test("choosing a provider preset marks the filled draft as unsaved, or displays its load error", async () => {
  for (const fail of [false, true]) {
    const current = page();
    const { rows, add } = current.list();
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
      assert.equal(current.dirty(), true);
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

// The API keys page: one editor and one list button for each key.
function keyPage() {
  const current = page();
  const { Element, HTMLInputElement: Input } = current.context;
  const root = new Element("api-keys", { "data-revision": "1" }, current.content);
  root.dataset.revision = "1";
  const options = new Map();
  const panels = [];
  function panel(id, status, { typed = "", error = "" } = {}) {
    const element = new Element(`keys-item-${id}`, { "data-key-panel": "", "data-credential-id": id }, root);
    element.dataset = { credentialId: id, keyStatus: status };
    const form = new Element("", { "data-key-form": "" }, element);
    const key = new Input("api_key", typed, form);
    const keyField = '[name="api_key"]';
    form.elements = { namedItem: () => key };
    const message = new Element("", { "data-key-message": "" }, element);
    const failure = new Element("", { "data-key-error": "" }, element);
    failure.textContent = error;
    element.queries = {
      "[data-key-message]": message, [keyField]: key,
      "[data-management-error], [data-key-error]": error ? failure : null,
    };
    element.querySelectorAll = (selector) => selector === "[data-key-form]" ? [form] : [];
    return { element, key, message, failure };
  }
  function add(id, status, settings) {
    const entry = panel(id, status, settings);
    entry.element.hidden = panels.length > 0;
    panels.push(entry);
    const option = new Element(`keys-option-${id}`, { "aria-controls": entry.element.id }, root);
    option.queries = { "[data-item-summary]": new Element(), "[data-dirty-marker]": new Element() };
    options.set(entry.element.id, option);
    return entry;
  }
  root.querySelectorAll = (selector) =>
    selector.includes("[data-key-panel]") || selector === "[data-credential-id]" ? panels.map((entry) => entry.element) : [];
  root.querySelector = (selector) => options.get(selector.match(/aria-controls="(.*)"/)?.[1]) ?? null;
  // What the server sends back after a save, in place of the key's editor.
  function replace(index, status, response, settings) {
    const before = panels[index].element;
    const ctx = { target: `#${before.id}`, sourceElement: before, response: { status: response } };
    current.emit("htmx:before:swap", current.document, ctx);
    ctx.target = before;
    panels[index] = panel(before.dataset.credentialId, status, settings);
    current.emit("htmx:after:swap", current.document, ctx);
    return panels[index];
  }
  // The whole page, as after deleting unassigned keys.
  function replaceAll(source) {
    const ctx = { target: root, sourceElement: source, response: { status: 200 } };
    current.emit("htmx:before:swap", current.document, ctx);
    const fresh = new Element("api-keys", { "data-revision": "1" }, current.content);
    Object.assign(fresh, { querySelectorAll: root.querySelectorAll, querySelector: root.querySelector });
    panels.forEach((entry, index) => {
      const { credentialId, keyStatus } = entry.element.dataset;
      panels[index] = panel(credentialId, keyStatus);
      panels[index].element.parentElement = fresh;
    });
    current.emit("htmx:after:swap", current.document, ctx);
    return panels;
  }
  return {
    ...current, add, replace, replaceAll,
    summary: (index) => options.get(panels[index].element.id).querySelector("[data-item-summary]").textContent,
    dirty: (index) => !options.get(panels[index].element.id).querySelector("[data-dirty-marker]").hidden,
    hidden: () => panels.map((entry) => entry.element.hidden),
  };
}

test("a typed key is marked in the list until it is saved", () => {
  const current = keyPage();
  const first = current.add("a", "No key saved");
  current.add("b", "Key saved");
  first.key.value = "secret";
  current.emit("input", first.key);
  assert.deepEqual([current.dirty(0), current.dirty(1)], [true, false]);
  const saved = current.replace(0, "Key saved", 200);
  assert.equal(current.summary(0), "Key saved");
  assert.equal(current.dirty(0), false);
  assert.equal(current.document.activeElement, saved.message);
});

test("key facts follow the API keys page", () => {
  const current = keyPage();
  const fact = (id) => Object.assign(new current.context.Element(), { dataset: { keyFact: id } });
  const facts = current.document.keyFacts = [fact("a"), fact("b")];
  current.add("a", "No key saved");
  current.emit("input");
  assert.deepEqual(facts.map((item) => item.textContent), ["No key saved", "Key status unavailable"]);
  current.replace(0, "Key saved", 200);
  assert.equal(facts[0].textContent, "Key saved");
  assert.equal(facts[0].hasAttribute("data-saved"), true);
});

// A profile's or provider's editor for the first key on the page.
function keyEntryRow(current, id) {
  const { Element } = current.context;
  const row = new Element("", { "data-draft-row": "" });
  const part = (name) => new Element("", { [name]: "" }, row);
  const fact = Object.assign(part("data-key-fact"), { dataset: { keyFact: id } });
  const names = ["data-key-entry", "data-key-add", "data-key-input", "data-key-save", "data-key-cancel",
    "data-key-entry-status", "data-item-link"];
  const parts = Object.fromEntries(names.map((name) => [name, part(name)]));
  row.queries = Object.fromEntries(names.map((name) => [`[${name}]`, parts[name]]));
  row.queries["[data-key-fact]"] = fact;
  parts["data-key-entry"].queries = row.queries;
  parts["data-key-input"].value = "";
  row.id = `row-${current.document.keyFacts?.length ?? 0}`;
  current.ids.set(row.id, row);
  current.document.keyFacts = [...current.document.keyFacts ?? [], fact];
  return { row, fact, entry: parts["data-key-entry"], add: parts["data-key-add"], input: parts["data-key-input"],
    save: parts["data-key-save"], cancel: parts["data-key-cancel"], status: parts["data-key-entry-status"],
    link: parts["data-item-link"] };
}

test("a key typed in a profile is the draft of the API keys page", () => {
  const current = keyPage();
  const { key, element } = current.add("a", "No key saved");
  element.queries["[data-key-form]"] = element.children[0];
  const [profile, provider] = [keyEntryRow(current, "a"), keyEntryRow(current, "a")];
  current.emit("input");
  assert.deepEqual([profile.add.hidden, profile.entry.hidden], [false, true]);
  current.emit("click", profile.add);
  assert.deepEqual([profile.add.hidden, profile.entry.hidden], [true, false]);
  assert.equal(provider.entry.hidden, true);
  assert.equal(current.document.activeElement, profile.input);

  profile.input.value = "secret";
  current.emit("input", profile.input);
  assert.equal(key.value, "secret");
  assert.equal(provider.input.value, "secret");
  assert.equal(current.dirty(0), true);

  current.emit("click", profile.cancel);
  assert.deepEqual([key.value, profile.input.value, profile.entry.hidden], ["", "", true]);
  assert.equal(current.dirty(0), false);
  assert.equal(current.document.activeElement, profile.add);

  current.emit("click", profile.add);
  current.emit("click", profile.save);
  assert.match(profile.status.textContent, /Enter an API key/);
});

for (const ok of [true, false]) {
  test(`saving a key in a profile ${ok ? "closes the field" : "shows the error there"}`, async () => {
    const current = keyPage();
    const { element } = current.add("a", "No key saved");
    const form = element.queries["[data-key-form]"] = element.children[0];
    const sent = [];
    form.requestSubmit = () => sent.push(form.elements.namedItem().value);
    const profile = keyEntryRow(current, "a");
    current.emit("input");
    current.emit("click", profile.add);
    profile.input.value = "secret";
    current.emit("input", profile.input);
    const enter = current.emit("keydown", profile.input, {}, { key: "Enter" });
    assert.equal(enter.prevented, true);
    assert.deepEqual(sent, ["secret"]);
    const ctx = { sourceElement: form, target: element, response: { status: ok ? 200 : 400 } };
    current.emit("htmx:before:request", current.document, ctx);
    assert.equal(profile.save.disabled, true);
    const after = current.replace(0, ok ? "Key saved" : "No key saved", ctx.response.status, { error: ok ? "" : "Refused" });
    after.element.queries["[data-key-form]"] = after.element.children[0];
    after.element.queries["[data-key-error]"] = ok ? null : after.failure;
    current.document.activeElement = current.document.body;
    current.emit("htmx:finally:request", current.document, ctx);
    await new Promise(setImmediate);
    assert.equal(profile.entry.hidden, ok);
    assert.equal(profile.add.hidden, true);
    assert.equal(profile.status.textContent, ok ? "API key saved." : "Refused");
    assert.equal(profile.save.disabled, false);
    assert.equal(current.document.activeElement, ok ? profile.link : profile.input);
  });
}

for (const switched of [true, false]) {
  test(switched ? "a key save says nothing about a provider chosen meanwhile"
    : "a key save without a reply does not repeat an earlier message", async () => {
    const current = keyPage();
    const { element } = current.add("a", "No key saved");
    current.add("b", "No key saved");
    const form = element.queries["[data-key-form]"] = element.children[0];
    element.queries["[data-key-error]"] = Object.assign(new current.context.Element(), { textContent: "Earlier" });
    form.requestSubmit = () => {};
    const profile = keyEntryRow(current, "a");
    current.emit("input");
    current.emit("click", profile.add);
    profile.input.value = "secret";
    current.emit("input", profile.input);
    current.emit("click", profile.save);
    const ctx = { sourceElement: form, target: element };
    current.emit("htmx:before:request", current.document, ctx);
    if (switched) {
      profile.fact.dataset.keyFact = "b";
      profile.status.textContent = "";
    }
    current.emit("htmx:finally:request", current.document, ctx);
    await new Promise(setImmediate);
    if (switched) assert.equal(profile.status.textContent, "");
    else assert.match(profile.status.textContent, /Could not confirm the save/);
  });
}

test("a quiet refresh of the keys keeps what was typed", () => {
  const current = keyPage();
  current.add("a", "Key saved", { typed: "secret" });
  current.ids.set("settings-keys", current.content);
  current.content.dataset = { collection: "keys", refresh: "quiet" };
  assert.deepEqual(current.replaceAll(current.content).map((entry) => entry.key.value), ["secret"]);
});

test("the key list is not replaced while a save is running, but reloads after it", () => {
  const current = keyPage();
  const { element } = current.add("a", "No key saved", { typed: "secret" });
  const form = element.children[0];
  current.ids.set("settings-keys", current.content);
  current.content.dataset = { collection: "keys", refresh: "quiet", url: "/ai-keys" };
  current.content.queries["[data-revision]"] = current.ids.get("api-keys");
  const loads = [];
  current.context.htmx.ajax = (...request) => loads.push(request[1]);
  current.context.refreshCollections({ keys: "2" });
  assert.deepEqual(loads, ["/ai-keys"]);

  form.matches = (selector) => selector === "#api-keys form";
  const save = { sourceElement: form, target: element, response: { status: 200 } };
  current.emit("htmx:before:request", current.document, save);
  const reload = { sourceElement: current.content, target: current.ids.get("api-keys"), response: { status: 200 } };
  assert.equal(current.emit("htmx:before:swap", current.document, reload).prevented, true);
  assert.equal(loads.length, 1);
  current.emit("htmx:finally:request", current.document, save);
  assert.deepEqual(loads, ["/ai-keys", "/ai-keys"]);
  assert.equal(current.emit("htmx:before:swap", current.document, reload).prevented, false);
});

test("a failed reload of the key list keeps the typed keys", () => {
  const current = keyPage();
  const { key } = current.add("a", "No key saved", { typed: "secret" });
  current.ids.set("settings-keys", current.content);
  current.content.dataset = { collection: "keys", refresh: "quiet" };
  current.content.querySelectorAll = () => [key.parentElement];
  const reload = {
    sourceElement: current.content, target: current.ids.get("api-keys"),
    response: { status: 503 }, text: "<section data-revision></section>",
  };
  assert.equal(current.emit("htmx:before:swap", current.document, reload).prevented, true);
  assert.match(current.status.textContent, /keys you typed are still here/);
  key.value = "";
  assert.equal(current.emit("htmx:before:swap", current.document, reload).prevented, false);
});

test("deleting unassigned keys keeps a key typed for a provider, but a revert drops it", () => {
  const current = keyPage();
  current.add("a", "Key saved");
  current.add("b", "No key saved", { typed: "secret" });
  assert.deepEqual(current.replaceAll(new current.context.Element()).map((entry) => entry.key.value), ["", "secret"]);
  assert.deepEqual([current.dirty(0), current.dirty(1)], [false, true]);
  assert.deepEqual(current.replaceAll(current.content).map((entry) => entry.key.value), ["", ""]);
});

test("saving a key that is not selected keeps the selection, unless it fails", () => {
  const current = keyPage();
  current.add("a", "Key saved", { error: "An older error" });
  current.add("b", "No key saved", { typed: "secret" });
  current.replace(1, "Key saved", 200);
  assert.deepEqual(current.hidden(), [false, true]);
  const failed = current.replace(1, "No key saved", 400, { error: "Refused" });
  assert.deepEqual(current.hidden(), [true, false]);
  assert.equal(current.document.activeElement.textContent, "Refused");
  assert.equal(failed.element.hidden, false);
});

test("unassigned API key checkboxes control the toggle-all and Delete button", () => {
  const current = page();
  const section = new current.context.Element("keys-item-unassigned", { "data-unassigned-keys": "" });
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
  const ctx = { sourceElement: current.content, target: current.content, response: { status: 503 } };
  const shown = current.emit("htmx:before:swap", current.document, { ...ctx, text: "<section data-revision></section>" });
  assert.equal(shown.prevented, false);
  const unusable = current.emit("htmx:before:swap", current.document, { ...ctx, text: "Error" });
  assert.equal(unusable.prevented, true);
  assert.match(current.status.textContent, /could not load/i);
});

test("the add button creates multiple named drafts with independent accessible controls", () => {
  const current = page();
  const { root, rows, add, options, shown } = current.list([]);
  current.emit("click", add);
  current.emit("click", add);
  assert.deepEqual(rows.map((r) => r.name.value), ["new 1", "new 2"]);
  assert.deepEqual(shown(), ["new 2"]);
  assert.equal(current.document.activeElement, rows[1].name);
  assert.equal(rows[1].name.selected, true);
  assert.notEqual(rows[0].name.id, rows[1].name.id);
  for (const row of rows) {
    assert.equal(row.label.getAttribute("for"), row.name.id);
    assert.equal(row.helpButton.getAttribute("popovertarget"), row.help.id);
    assert.equal(row.form.elements[1].getAttribute("aria-describedby"), `management-error-personas ${row.help.id}`);
    assert.equal(row.item.processed, true);
    const number = row.form.elements.namedItem("draft_number").value;
    assert.equal(row.discovery.id, `model-discovery-new-${number}`);
    assert.equal(row.refresh.getAttribute("hx-target"), `#${row.discovery.id}`);
  }
  rows[0].name.value = "Renamed";
  current.emit("input", rows[0].name);
  assert.equal(options[0].querySelector("[data-row-label]").textContent, "Renamed");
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
  assert.equal(rows[2].item.hidden, false);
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
  rows[1].details.open = true;
  const ctx = { target: "#management-personas", response: { status: 409 } };
  current.emit("htmx:before:swap", current.document, ctx);
  current.emit("htmx:after:swap", current.document, ctx);
  assert.deepEqual(rows.map((r) => r.details.open), [false, true]);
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
  const affected = new Element("", {}, form);
  form.queries = {
    '[name="confirm_connection_change"]': connection,
    '[name="confirm_external"]': external,
    "[data-affected-profiles]": affected,
    '[name="confirm_shared"]': shared,
  };
  item.queries = { form };
  item.id = "providers-item-p1";
  const option = new Element("", {}, list.root);
  option.queries = {
    "[data-row-label]": new Element(),
    "[data-dirty-marker]": new Element(),
    "[data-option-deleted]": new Element(),
    "[data-item-summary]": new Element(),
  };
  method.selectedOptions = [{ textContent: "Chat Completions" }];
  list.root.querySelector = () => option;
  list.root.rows = [item];

  current.context.updateManagementDrafts();
  // Nothing changed, so nothing needs approval again, not even the saved
  // model-list URL on a different server.
  assert.equal(connection.hidden, true);
  assert.equal(external.hidden, true);
  assert.equal(shared.hidden, true);
  assert.equal(option.queries["[data-item-summary]"].textContent, "Chat Completions · 2 profiles");

  url.value = "https://other.example/";
  discoveryUrl.value = "https://disc.example.com/models?extra=1";
  current.emit("input", url);
  assert.equal(connection.hidden, false);
  assert.equal(external.hidden, false);
  assert.equal(shared.hidden, false);

  assert.match(affected.textContent, /all 2 model profiles/);
  item.dataset.providerProfiles = "0";
  current.emit("input", url);
  assert.equal(shared.hidden, true);
  assert.equal(affected.textContent, "");

  assert.deepEqual([discoveryUrl.required, protocol.required], [false, true]);

  discoveryUrl.value = "";
  current.emit("input", url);
  assert.equal(external.hidden, true);
  assert.deepEqual([discoveryUrl.required, protocol.required], [false, false]);
  protocol.value = "OpenAI";
  current.emit("change", protocol);
  assert.deepEqual([discoveryUrl.required, protocol.required], [true, false]);
});

test("hidden parts of an editor stay hidden although they are styled with a display", () => {
  const css = fs.readFileSync(path.join(__dirname, "../../src/web/static/style.css"), "utf8");
  assert.match(css, /\.item-editor \[hidden\] \{\s*display: none;\s*\}/);
});

test("popovers only set display while open, so closed ones stay hidden", () => {
  const css = fs.readFileSync(path.join(__dirname, "../../src/web/static/style.css"), "utf8")
    .replace(/\/\*[\s\S]*?\*\//g, "");
  const popover = /\.(navigation|model-help|conversation-filter)-popover(?![\w-])(?!:popover-open)[^\s>+~]*$/;
  for (const [, selectors, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (!/(^|;)\s*display\s*:/.test(body)) continue;
    for (const selector of selectors.split(",")) {
      assert.doesNotMatch(selector.trim(), popover);
    }
  }
});
