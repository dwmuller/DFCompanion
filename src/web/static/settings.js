// The Settings window. The server sends the whole current state; this page
// merges it with the player's unsaved edits.
const form = document.getElementById("settings-form");
const applyButton = document.getElementById("settings-apply");
const revertButton = document.getElementById("settings-revert");
const closeDialog = document.getElementById("settings-close-dialog");
const statusLine = document.getElementById("settings-status");

// A fortress-scoped field cannot be carried over to another fortress.
const fields = ["model", "persona"].map((name) => {
  const root = document.querySelector(`[data-setting="${name}"]`);
  return {
    name,
    fortressScoped: name === "persona",
    select: root.querySelector("select"),
    unsaved: root.querySelector(".setting-unsaved"),
    conflict: root.querySelector(".setting-conflict"),
    keep: root.querySelector('[data-conflict="keep"]'),
    use: root.querySelector('[data-conflict="use"]'),
    reason: root.querySelector(".setting-reason"),
    base: null,
    server: "",
    // "elsewhere": another save changed the value; "lost": the fortress changed.
    state: "",
  };
});

let session = "";
let saving = false;
let reportedDirty;

const isDirty = (field) => field.base !== null && field.select.value !== field.base;
const hasDrafts = () => fields.some(isDirty);
// Present only in the native window, which intercepts closing.
const native = () => window.ipc;

function labelOf(field, value) {
  const option = Array.from(field.select.options).find((item) => item.value === value);
  return option ? option.textContent : value;
}

function setOptions(field, options) {
  const selected = field.select.value;
  const keep = isDirty(field) && !options.some((option) => option.value === selected);
  const items = options.map(({ value, label }) => new Option(label, value));
  if (keep) items.push(new Option(`${labelOf(field, selected)} (no longer available)`, selected));
  field.select.replaceChildren(...items);
  field.select.value = selected;
}

function adopt(field, value) {
  field.base = value;
  field.select.value = value;
  field.state = "";
}

function merge(field, data, sessionChanged) {
  const dirty = isDirty(field);
  setOptions(field, data.options);
  field.server = data.value;
  if (field.fortressScoped && sessionChanged && dirty) {
    field.state = "lost";
  } else if (field.state === "lost") {
    return;
  } else if (!dirty || field.select.value === data.value) {
    adopt(field, data.value);
  } else if (data.value !== field.base) {
    field.state = "elsewhere";
  } else {
    field.state = "";
  }
}

function update() {
  const drafts = hasDrafts();
  const blocked = fields.some((field) => field.state !== "");
  for (const field of fields) {
    field.unsaved.hidden = !isDirty(field);
    field.conflict.hidden = field.state === "";
    const message = field.conflict.querySelector("p");
    field.keep.hidden = field.state === "lost";
    field.use.textContent = field.state === "lost" ? "Discard my edit" : "Use the new value";
    const text = field.state === "lost"
      ? "The fortress changed. This edit cannot be saved here."
      : field.state === "elsewhere"
        ? `Changed elsewhere since you started editing. New value: ${labelOf(field, field.server)}.`
        : "";
    if (message.textContent !== text) message.textContent = text;
  }
  applyButton.disabled = saving || !drafts || blocked;
  revertButton.disabled = saving || !drafts;
  if (native() && drafts !== reportedDirty) native().postMessage(drafts ? "dirty:1" : "dirty:0");
  reportedDirty = drafts;
}

function show(snapshot) {
  const sessionChanged = snapshot.session !== session;
  session = snapshot.session;
  document.documentElement.dataset.theme = snapshot.theme;
  const info = {
    default_persona: snapshot.default_persona,
    currency: snapshot.currency,
    fortress: snapshot.fortress ? `· ${snapshot.fortress}` : "",
    enforcement: snapshot.enforcement ? "On" : "Off",
    spending_limit: `${snapshot.currency}${snapshot.spending_limit}`,
    expenditure: `${snapshot.currency}${snapshot.expenditure.toFixed(4)}`,
  };
  for (const [key, value] of Object.entries(info)) {
    document.querySelector(`[data-info="${key}"]`).textContent = value;
  }
  for (const field of fields) {
    const data = snapshot[field.name];
    merge(field, data, sessionChanged);
    field.select.disabled = saving || (data.unavailable !== "" && field.state !== "lost");
    if (field.reason) field.reason.textContent = data.unavailable;
  }
  update();
}

function revert() {
  for (const field of fields) adopt(field, field.server);
  statusLine.textContent = "";
  update();
}

// Returns whether every draft was saved.
async function save() {
  if (!hasDrafts()) return true;
  if (saving || fields.some((field) => field.state !== "")) {
    statusLine.textContent = "Resolve the changed values before saving.";
    return false;
  }
  const edited = fields.filter(isDirty);
  const body = new URLSearchParams({ session });
  for (const field of edited) {
    body.set(field.name, field.select.value);
    body.set(`${field.name}_base`, field.base);
  }
  saving = true;
  statusLine.textContent = "Saving...";
  update();
  let saved = false;
  try {
    const response = await fetch("/api/settings-window", { method: "POST", body });
    const reply = await response.json();
    saving = false;
    if (response.ok) {
      for (const field of edited) field.base = field.select.value;
      saved = true;
    }
    if (reply.snapshot) show(reply.snapshot);
    statusLine.textContent = reply.error;
  } catch {
    saving = false;
    statusLine.textContent = "Could not confirm the save. Check the values and try again.";
  }
  update();
  return saved;
}

function finishClose() {
  if (native()) {
    native().postMessage("close");
    return;
  }
  window.close();
  statusLine.textContent = "You can close this tab.";
}

// Also called by the native window when it is asked to close with drafts.
function requestClose() {
  if (!hasDrafts()) {
    finishClose();
  } else if (!closeDialog.open) {
    closeDialog.showModal();
  }
}
window.dfcRequestClose = requestClose;

async function answerClose(answer) {
  closeDialog.close();
  if (answer === "save" && (await save())) {
    finishClose();
  } else if (answer === "discard") {
    revert();
    finishClose();
  } else if (native()) {
    native().postMessage("cancel");
  }
}

for (const field of fields) {
  field.keep.addEventListener("click", () => {
    field.base = field.server;
    field.state = "";
    statusLine.textContent = "";
    update();
    field.select.focus();
  });
  field.use.addEventListener("click", () => {
    adopt(field, field.server);
    statusLine.textContent = "";
    update();
    field.select.focus();
  });
}
form.addEventListener("change", () => {
  statusLine.textContent = "";
  update();
});
form.addEventListener("submit", (event) => {
  event.preventDefault();
  save();
});
revertButton.addEventListener("click", revert);
document.getElementById("settings-close").addEventListener("click", requestClose);
for (const button of closeDialog.querySelectorAll("[data-close]")) {
  button.addEventListener("click", () => answerClose(button.dataset.close));
}
// Esc on the dialog means Cancel.
closeDialog.addEventListener("cancel", (event) => {
  event.preventDefault();
  answerClose("cancel");
});
window.addEventListener("beforeunload", (event) => {
  if (!native() && hasDrafts()) {
    event.preventDefault();
    event.returnValue = "";
  }
});

const source = new EventSource("/settings-events");
source.addEventListener("snapshot", (event) => show(JSON.parse(event.data)));
source.addEventListener("error", () => {
  statusLine.textContent = "Connection to DFCompanion lost. Retrying...";
});
source.addEventListener("open", () => {
  if (statusLine.textContent.startsWith("Connection")) statusLine.textContent = "";
});
update();
