const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const script = fs.readFileSync(path.join(__dirname, "../../src/web/static/preferences.js"), "utf8");

function page(id = "theme-form", savedValue = "light") {
  const handlers = new Map();
  const inputs = id === "theme-form"
    ? ["system", "light", "dark"].map((value) => ({ type: "radio", value, checked: value === savedValue }))
    : [{ type: "checkbox", value: "true", checked: savedValue === "true" }];
  let text = "";
  let confirmation;
  const status = {
    attributes: {},
    setAttribute(name, value) { this.attributes[name] = value; },
    get textContent() { return text; },
    set textContent(value) { text = value; confirmation = undefined; },
    querySelector: () => confirmation === undefined ? null : { dataset: { preferenceValue: confirmation } },
  };
  const form = {
    id, dataset: { savedValue },
    querySelectorAll: () => inputs,
    querySelector: () => status,
    addEventListener: (name, handler) => handlers.set(name, handler),
  };
  const document = {
    body: {},
    documentElement: { dataset: { theme: "light" } },
    querySelectorAll: () => [form],
  };
  document.activeElement = document.body;
  for (const input of inputs) {
    input.isConnected = true;
    input.focus = () => { document.activeElement = input; };
  }
  vm.runInNewContext(script, { document, queueMicrotask });
  return {
    inputs, status, form, document,
    change() { handlers.get("change")(); },
    finish(response, value, error) {
      confirmation = value;
      handlers.get("htmx:finally:request")({ detail: { ctx: { response, text: error } } });
    },
  };
}

test("applies a confirmed theme immediately and preserves radio mutual exclusion", () => {
  const current = page();
  current.inputs[1].checked = true;
  current.change();
  assert.equal(current.document.documentElement.dataset.theme, "light");
  current.finish({ status: 200 }, "dark");
  assert.equal(current.document.documentElement.dataset.theme, "dark");
  assert.equal(current.form.dataset.savedValue, "dark");
  assert.deepEqual(current.inputs.map((input) => input.checked), [false, false, true]);
  current.change();
  current.finish({ status: 200 }, "light");
  assert.deepEqual(current.inputs.map((input) => input.checked), [false, true, false]);
  assert.equal(current.document.documentElement.dataset.theme, "light");
});

test("applies the system theme from a confirmed save", () => {
  const current = page();
  current.inputs[0].checked = true;
  current.change();
  current.finish({ status: 200 }, "system");
  assert.equal(current.document.documentElement.dataset.theme, "system");
  assert.equal(current.form.dataset.savedValue, "system");
  assert.deepEqual(current.inputs.map((input) => input.checked), [true, false, false]);
});

test("restores the saved theme and reports server or transport failures", () => {
  for (const response of [undefined, { status: 500 }, { status: 403 }]) {
    const current = page();
    current.inputs[2].checked = true;
    current.change();
    current.finish(response, undefined, response ? "Could not save the theme." : undefined);
    assert.equal(current.document.documentElement.dataset.theme, "light");
    assert.deepEqual(current.inputs.map((input) => input.checked), [false, true, false]);
    assert.match(current.status.textContent, /could not/i);
    assert.equal(current.status.attributes.role, "alert");
  }
});

test("does not accept missing, invalid, or stale save confirmation", () => {
  for (const value of [undefined, "auto", "true"]) {
    const current = page();
    current.change();
    current.finish({ status: 200 }, value);
    assert.equal(current.document.documentElement.dataset.theme, "light");
    assert.match(current.status.textContent, /could not confirm/i);
  }
  const current = page();
  current.finish({ status: 200 }, "dark");
  current.change();
  current.finish({ status: 200 });
  assert.deepEqual(current.inputs.map((input) => input.checked), [false, false, true]);
  assert.match(current.status.textContent, /could not confirm/i);
});

test("confirms checked and unchecked focus preferences, and rolls back errors", () => {
  const current = page("chat-focus-form", "true");
  current.inputs[0].checked = false;
  current.change();
  current.finish({ status: 200 }, "false");
  assert.equal(current.inputs[0].checked, false);
  assert.equal(current.form.dataset.savedValue, "false");
  current.inputs[0].checked = true;
  current.change();
  current.finish(undefined);
  assert.equal(current.inputs[0].checked, false);
  assert.match(current.status.textContent, /could not confirm/i);
  current.change();
  current.finish({ status: 200 }, "true");
  assert.equal(current.inputs[0].checked, true);
});

test("restores input focus after temporary disabling, on success or failure", async () => {
  for (const response of [undefined, { status: 200 }]) {
    const current = page("chat-focus-form", "true");
    current.inputs[0].focus();
    current.change();
    current.document.activeElement = current.document.body;
    current.finish(response, response ? "false" : undefined);
    await new Promise(queueMicrotask);
    assert.equal(current.document.activeElement, current.inputs[0]);
  }
});

test("does not steal focus if another control was selected while saving", async () => {
  const current = page();
  current.inputs[1].focus();
  current.change();
  const otherControl = {};
  current.document.activeElement = otherControl;
  current.finish({ status: 200 }, "dark");
  await new Promise(queueMicrotask);
  assert.equal(current.document.activeElement, otherControl);
});
