// The Settings window. The server sends the whole current state; this page
// merges it with the player's unsaved edits. Collection pages (Personas, Model
// profiles, Providers, API keys) are handled in ai-configurations.js.
const applyButton = document.getElementById("settings-apply");
const closeDialog = document.getElementById("settings-close-dialog");
const statusLine = document.getElementById("settings-status");

const pages = ["general", "fortress", "personas", "models", "providers", "keys", "spending"].map((name) => ({
  name,
  section: document.querySelector(`[data-page="${name}"]`),
  revert: document.querySelector(`[data-page="${name}"] [data-revert]`),
  link: document.querySelector(`[data-page-link="${name}"]`),
}));
const collections = ["personas", "models", "providers", "keys"];
// Choices come before the lists they refer to. Model profiles come before
// providers, because a provider can be deleted only once no profile uses it.
const saveOrder = ["general", "fortress", "spending", "models", "providers", "personas", "keys"];

const fields = Object.entries({
  general: ["currency", "default_persona", "model"],
  fortress: ["persona", "event_turns", "periodic_turns"],
  spending: ["enforcement", "pause_game", "spending_limit"],
}).flatMap(([page, names]) => names.map((name) => {
  const root = document.querySelector(`[data-setting="${name}"]`);
  return {
    name,
    page,
    control: document.getElementById(`setting-${name}`),
    conflict: root.querySelector(".setting-conflict"),
    keep: root.querySelector('[data-conflict="keep"]'),
    use: root.querySelector('[data-conflict="use"]'),
    base: null,
    server: "",
    options: "",
    // "elsewhere": another save changed the value; "lost": the fortress
    // changed, and its edits cannot be carried over to another one.
    state: "",
  };
}));

let session = "";
let fortressUnavailable = "";
let currentPage = "general";
let saving = false;
let reportedDirty;
// The items whose links were followed to get to the current page, oldest first.
let trail = [];
const mainArea = document.querySelector(".settings-main");
const backButton = document.getElementById("settings-back");

const isCheckbox = (field) => field.control.type === "checkbox";
const valueOf = (field) => isCheckbox(field) ? String(field.control.checked) : field.control.value;
function setValue(field, value) {
  if (isCheckbox(field)) field.control.checked = value === "true";
  // Setting the same value again would disturb a number that is being typed.
  else if (field.control.value !== value) field.control.value = value;
}
// "2.50" is the same amount as "2.5".
const sameValue = (field, a, b) =>
  a === b || field.control.type === "number" && a !== "" && b !== "" && Number(a) === Number(b);
const isDirty = (field) => field.base !== null && !sameValue(field, valueOf(field), field.base);
const fieldsOn = (page) => fields.filter((field) => field.page === page);
const pageHasDrafts = (page) =>
  collections.includes(page) ? collectionHasDrafts(page) : fieldsOn(page).some(isDirty);
const pagesWithDrafts = () => saveOrder.filter(pageHasDrafts);
// Present only in the native window, which intercepts closing.
const native = () => window.ipc;

function labelOf(field, value) {
  if (isCheckbox(field)) return value === "true" ? "On" : "Off";
  const option = Array.from(field.control.options ?? []).find((item) => item.value === value);
  return option ? option.textContent : value;
}

function setOptions(field, options) {
  // Rebuilding an unchanged list would close it while the player is choosing.
  const key = JSON.stringify(options);
  if (!options.length || key === field.options) return;
  field.options = key;
  const selected = field.control.value;
  const keep = isDirty(field) && !options.some((option) => option.value === selected);
  const items = options.map(({ value, label }) => new Option(label, value));
  if (keep) items.push(new Option(`${labelOf(field, selected)} (no longer available)`, selected));
  field.control.replaceChildren(...items);
  field.control.value = selected;
}

function adopt(field, value) {
  field.base = value;
  setValue(field, value);
  field.state = "";
}

function merge(field, data, sessionChanged) {
  const dirty = isDirty(field);
  setOptions(field, data.options);
  field.server = data.value;
  if (field.page === "fortress" && sessionChanged && dirty) {
    field.state = "lost";
  } else if (field.state === "lost") {
    return;
  } else if (!dirty && data.value === field.base) {
    field.state = "";
  } else if (!dirty || sameValue(field, valueOf(field), data.value)) {
    adopt(field, data.value);
  } else if (data.value !== field.base) {
    field.state = "elsewhere";
  } else {
    field.state = "";
  }
}

function update() {
  for (const field of fields) {
    field.control.disabled = field.base === null || field.page === "fortress" && fortressUnavailable !== "";
    field.conflict.hidden = field.state === "";
    field.keep.hidden = field.state === "lost";
    field.use.textContent = field.state === "lost" ? "Discard my edit" : "Use the new value";
    const message = field.conflict.querySelector("p");
    const text = field.state === "lost"
      ? "The fortress changed. This edit cannot be saved here."
      : field.state === "elsewhere"
        ? `Changed elsewhere since you started editing. New value: ${labelOf(field, field.server)}.`
        : "";
    if (message.textContent !== text) message.textContent = text;
  }
  const busy = saving || collectionIsSaving();
  for (const page of pages) {
    page.section.hidden = page.name !== currentPage;
    page.link.setAttribute("aria-selected", String(page.name === currentPage));
    page.link.setAttribute("tabindex", page.name === currentPage ? "0" : "-1");
    const drafts = pageHasDrafts(page.name);
    page.link.querySelector(".settings-dot").hidden = !drafts;
    page.revert.disabled = busy || !drafts;
  }
  backButton.hidden = !trail.length;
  if (trail.length) backButton.querySelector("[data-back-name]").textContent = trail.at(-1).name;
  const costNote = document.getElementById("setting-persona-cost");
  const cost = isDirty(fields.find((field) => field.name === "persona"))
    ? "Changing the Persona can make the next requests cost more, because cached prompt context may not be reused."
    : "";
  if (costNote.textContent !== cost) costNote.textContent = cost;
  const dirty = pagesWithDrafts().length > 0;
  applyButton.disabled = busy || !dirty;
  if (native() && dirty !== reportedDirty) native().postMessage(dirty ? "dirty:1" : "dirty:0");
  reportedDirty = dirty;
}

function show(snapshot) {
  const sessionChanged = snapshot.session !== session;
  session = snapshot.session;
  fortressUnavailable = snapshot.fortress_unavailable;
  document.documentElement.dataset.theme = snapshot.theme;
  const info = {
    fortress: snapshot.fortress,
    fortress_unavailable: snapshot.fortress_unavailable,
    currency: snapshot.currency,
    expenditure: `${snapshot.currency}${snapshot.expenditure}`,
    budget_error: snapshot.budget_error,
  };
  for (const [key, value] of Object.entries(info)) {
    const element = document.querySelector(`[data-info="${key}"]`);
    if (element.textContent !== value) element.textContent = value;
  }
  for (const field of fields) merge(field, snapshot.fields[field.name], sessionChanged);
  refreshCollections(snapshot.lists);
  update();
}

// Pages are addressed by the URL fragment, which the main window also sets.
function showPage(name, focus = true) {
  if (!pages.some((page) => page.name === name)) return;
  if (name !== currentPage) {
    statusLine.textContent = "";
    trail = [];
  }
  currentPage = name;
  update();
  if (focus) pages.find((page) => page.name === name).link.focus();
}

function goToPage(name) {
  if (location.hash === `#${name}`) showPage(name);
  else location.hash = name;
  // The hash change arrives later, but the page has to be visible now.
  showPage(name);
}

// Opens the item a link in another item's editor refers to.
function followLink(link) {
  const source = link.closest("[data-draft-row]");
  const page = link.dataset.itemLink;
  const followed = [...trail, {
    page: currentPage,
    id: source.id,
    name: optionFor(source).querySelector("[data-row-label]").textContent,
    link: page,
    scroll: mainArea.scrollTop,
  }];
  goToPage(page);
  trail = followed;
  update();
  mainArea.scrollTop = 0;
  const item = document.getElementById(`${page}-item-${link.dataset.itemId}`);
  if (!item) return;
  showRow(item);
  optionFor(item).focus();
}

function goBack() {
  const from = trail.at(-1);
  const earlier = trail.slice(0, -1);
  goToPage(from.page);
  trail = earlier;
  update();
  // A new item has another ID once it is saved, but it is still selected.
  let item = document.getElementById(from.id);
  if (item) showRow(item);
  else item = document.querySelector(`[data-page="${from.page}"] [data-draft-row]:not([hidden])`);
  mainArea.scrollTop = from.scroll;
  item?.querySelector(`[data-item-link="${from.link}"]`)?.focus();
}

function revertPage(page, closing = false) {
  if (collections.includes(page)) return revertCollection(page, closing);
  for (const field of fieldsOn(page)) adopt(field, field.server);
}

async function send(url, body) {
  const response = await fetch(url, { method: "POST", body });
  return { ok: response.ok, reply: await response.json() };
}

// Returns whether every draft on the page was saved.
async function saveFields(page) {
  const edited = fieldsOn(page).filter(isDirty);
  const body = new URLSearchParams({ session });
  const sent = edited.map((field) => [field, valueOf(field)]);
  for (const [field, value] of sent) {
    body.set(field.name, value);
    body.set(`${field.name}_base`, field.base);
  }
  try {
    const { ok, reply } = await send("/api/settings-window", body);
    // Anything edited while saving stays an edit of the value just saved.
    if (ok) for (const [field, value] of sent) field.base = value;
    if (reply.snapshot) show(reply.snapshot);
    statusLine.textContent = reply.error;
    return ok;
  } catch {
    statusLine.textContent = "Could not confirm the save. Check the values and try again.";
    return false;
  }
}

function pageIsReady(page) {
  if (collections.includes(page)) return collectionIsValid(page);
  return fieldsOn(page).filter(isDirty)
    .every((field) => field.state === "" && (field.control.checkValidity?.() ?? true));
}

// Shows a page and what has to be fixed there.
function showProblem(page) {
  goToPage(page);
  if (collections.includes(page)) {
    reportCollectionProblem(page);
    return;
  }
  const edited = fieldsOn(page).filter(isDirty);
  const conflict = edited.find((field) => field.state !== "");
  if (conflict) {
    statusLine.textContent = "Resolve the changed values before saving.";
    conflict.use.focus();
  } else {
    edited.every((field) => field.control.reportValidity?.() ?? true);
  }
}

// Saves every page. Nothing is sent while any page still has a problem that can
// be found here; if the server refuses a page, the ones after it stay unsaved.
async function saveAll() {
  if (saving || collectionIsSaving()) return false;
  const drafts = pagesWithDrafts();
  const problem = drafts.find((page) => !pageIsReady(page));
  if (problem) {
    showProblem(problem);
    return false;
  }
  saving = true;
  statusLine.textContent = "Saving...";
  update();
  let failed = "";
  try {
    for (const page of drafts) {
      // An earlier save can report that this page's values are already set.
      if (!pageHasDrafts(page)) continue;
      failed = page;
      if (!(await (collections.includes(page) ? saveCollection(page) : saveFields(page)))) break;
      failed = "";
    }
  } finally {
    saving = false;
    const message = statusLine.textContent === "Saving..." ? "" : statusLine.textContent;
    if (failed) showProblem(failed);
    statusLine.textContent = failed ? message || "Not saved." : "";
    update();
  }
  // The pressed button is disabled now, which would strand the keyboard.
  if (!failed && document.activeElement === document.body) {
    document.getElementById(`settings-${currentPage}-heading`).focus();
  }
  return !failed;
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
  const adding = document.getElementById("new-provider-dialog");
  if (adding.open) {
    adding.querySelector("[data-new-provider-error]").textContent =
      "Save or cancel this provider before closing Settings.";
    if (native()) native().postMessage("cancel");
  } else if (saving || collectionIsSaving()) {
    statusLine.textContent = "Wait for the current save to finish before closing.";
    if (native()) native().postMessage("cancel");
  } else if (!pagesWithDrafts().length) {
    finishClose();
  } else if (!closeDialog.open) {
    const names = pages.filter((page) => pageHasDrafts(page.name))
      .map((page) => document.getElementById(`settings-${page.name}-heading`).textContent);
    document.getElementById("settings-close-pages").textContent = `Unsaved changes: ${names.join(", ")}.`;
    closeDialog.showModal();
  }
}
window.dfcRequestClose = requestClose;

async function answerClose(answer) {
  closeDialog.close();
  if (answer === "save" && (await saveAll())) {
    finishClose();
  } else if (answer === "discard") {
    for (const page of pagesWithDrafts()) revertPage(page, true);
    update();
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
    field.control.focus();
  });
  field.use.addEventListener("click", () => {
    adopt(field, field.server);
    statusLine.textContent = "";
    update();
    field.control.focus();
  });
  const edited = () => {
    statusLine.textContent = "";
    update();
  };
  field.control.addEventListener("input", edited);
  field.control.addEventListener("change", edited);
}
document.addEventListener("settings-drafts", update);
applyButton.addEventListener("click", saveAll);
backButton.addEventListener("click", goBack);
document.addEventListener("click", (event) => {
  const link = event.target.closest?.("[data-item-link]");
  if (!link) return;
  event.preventDefault();
  followLink(link);
});
for (const { name, link, revert } of pages) {
  link.addEventListener("click", () => showPage(name));
  revert.addEventListener("click", () => {
    if (collections.includes(name) && !window.confirm("Discard the unsaved changes on this page?")) return;
    revertPage(name);
    statusLine.textContent = "";
    update();
    document.getElementById(`settings-${name}-heading`).focus();
  });
}
document.getElementById("settings-reset-expenditure").addEventListener("click", async () => {
  if (!window.confirm("Reset cumulative estimated expenditure to zero? This cannot be undone.")) return;
  try {
    const { reply } = await send("/api/settings-window/reset-expenditure");
    if (reply.snapshot) show(reply.snapshot);
    statusLine.textContent = reply.error || "Expenditure reset.";
  } catch {
    statusLine.textContent = "Could not confirm the reset. Check the amount and try again.";
  }
});
document.getElementById("settings-close").addEventListener("click", requestClose);
for (const button of closeDialog.querySelectorAll("[data-close]")) {
  button.addEventListener("click", () => answerClose(button.dataset.close));
}
// Esc on the dialog means Cancel.
closeDialog.addEventListener("cancel", (event) => {
  event.preventDefault();
  answerClose("cancel");
});
window.addEventListener("hashchange", () => {
  const name = location.hash.slice(1);
  if (name !== currentPage) showPage(name);
});
window.addEventListener("beforeunload", (event) => {
  if (!native() && pagesWithDrafts().length) {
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
showPage(location.hash.slice(1) || "general", false);
update();
