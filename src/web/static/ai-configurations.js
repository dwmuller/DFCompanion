let providerPresetsPromise = null;

function managementRequestTarget(ctx) {
  return typeof ctx.target === "string" ? document.querySelector(ctx.target) : ctx.target;
}

function formHasChanges(form) {
  if (form.hasAttribute("data-unsaved")) return true;
  return Array.from(form.elements).some((control) => {
    if (!control.name || control.hasAttribute("data-ignore-dirty")) return false;
    if (control instanceof HTMLInputElement) {
      if (["hidden", "submit", "button", "reset"].includes(control.type)) return false;
      if (["checkbox", "radio"].includes(control.type)) return control.checked !== control.defaultChecked;
      return control.value !== control.defaultValue;
    }
    if (control instanceof HTMLTextAreaElement) return control.value !== control.defaultValue;
    if (control instanceof HTMLSelectElement) {
      const selected = Array.from(control.options).find((option) => option.defaultSelected) ?? control.options[0];
      return control.value !== (selected?.value ?? "");
    }
    return false;
  });
}

function managementHasChanges(list) {
  return Array.from(list.querySelectorAll("[data-draft-row]")).some((row) =>
    row.dataset.deleted === "true" || formHasChanges(row.querySelector("form")));
}

// The editors beside a list: of items, or of API keys.
const editorSelector = "[data-draft-row], [data-key-panel]";

// The list button that shows a row's editor.
function optionFor(row) {
  return row.closest("[data-revision]")
    .querySelector(`[data-item-option][aria-controls="${row.id}"]`);
}

// Selects a row in its list, which shows its editor.
function showRow(row) {
  for (const other of row.closest("[data-revision]").querySelectorAll(editorSelector)) {
    other.hidden = other !== row;
    optionFor(other).setAttribute("aria-selected", String(other === row));
    optionFor(other).setAttribute("tabindex", other === row ? "0" : "-1");
  }
  optionFor(row).scrollIntoView({ block: "nearest" });
}

// The Settings sidebar and each list of items are one Tab stop, so Tab leaves
// them; these keys choose a tab. Left and Right are for the sidebar when it is
// across the top of a narrow window.
document.addEventListener("keydown", (event) => {
  const tab = event.target.closest?.('[role="tab"]');
  if (!tab || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const tabs = Array.from(tab.closest('[role="tablist"]').querySelectorAll('[role="tab"]'));
  const index = tabs.indexOf(tab);
  const previous = tabs[index - 1] ?? tab;
  const following = tabs[index + 1] ?? tab;
  const next = {
    ArrowUp: previous,
    ArrowLeft: previous,
    ArrowDown: following,
    ArrowRight: following,
    Home: tabs[0],
    End: tabs[tabs.length - 1],
  }[event.key];
  if (!next) return;
  event.preventDefault();
  next.click();
  next.focus();
});

/// The origin of a URL, or "" when it cannot be parsed (so nothing is treated
/// as cross-origin when values are malformed).
function providerOrigin(value) {
  try {
    return new URL(value).origin;
  } catch {
    return "";
  }
}

/// Shows or hides a provider confirmation checkbox by hiding its label wrapper
/// (the control itself in test DOMs that cannot resolve the wrapper).
function toggleConfirmation(control, visible) {
  if (!control) return;
  const label = control.closest?.("label");
  (label || control).hidden = !visible;
}

/// Shows each provider confirmation checkbox only when the server would
/// require it: the connection change confirmation when the interaction method
/// or base URL differs from the saved value, the different-origin approval when
/// discovery changed and the model-list URL has a different origin from the chat
/// connection, and the shared-provider confirmation when discovery changed for a
/// shared provider.
function updateProviderConfirmations(row) {
  const form = row.querySelector("form");
  if (!form?.elements?.namedItem) return;
  const method = form.elements.namedItem("interaction_method");
  const url = form.elements.namedItem("url");
  const confirmConnection = form.querySelector('[name="confirm_connection_change"]');
  if (confirmConnection) {
    // Only saved rows can have a changed connection; new providers have no
    // saved values and the server never requires the confirmation for them.
    // The saved method/URL come from server-rendered data attributes, which
    // are exact and survive any re-render, unlike defaultValue guesses.
    const connectionChanged = Boolean(row.dataset.id && method && url) &&
      (method.value !== row.dataset.connectionMethod ||
        url.value !== row.dataset.connectionUrl);
    toggleConfirmation(confirmConnection, connectionChanged);
    const affected = form.querySelector("[data-affected-profiles]");
    const count = Number(row.dataset.providerProfiles || 0);
    if (affected) {
      affected.textContent = count === 0 ? "" :
        ` This also changes ${count === 1 ? "the model profile" : `all ${count} model profiles`} using this provider.`;
    }
  }
  const discoveryUrl = form.elements.namedItem("discovery_url");
  const protocol = form.elements.namedItem("discovery_protocol");
  // A model-list URL and its protocol are only usable together.
  if (discoveryUrl && protocol) {
    discoveryUrl.required = protocol.value !== "";
    protocol.required = discoveryUrl.value.trim() !== "";
  }
  const discoveryChanged =
    (discoveryUrl?.value ?? "") !== (row.dataset.discoveryUrl ?? "") ||
    (protocol?.value ?? "") !== (row.dataset.discoveryProtocol ?? "");
  const confirmExternal = form.querySelector('[name="confirm_external"]');
  if (confirmExternal && discoveryUrl && url) {
    const external = discoveryChanged && discoveryUrl.value.trim() !== "" &&
      providerOrigin(discoveryUrl.value) !== providerOrigin(url.value);
    toggleConfirmation(confirmExternal, external);
  }
  const confirmShared = form.querySelector('[name="confirm_shared"]');
  if (confirmShared && discoveryUrl && protocol) {
    const shared = Number(row.dataset.providerProfiles || 0) > 1;
    toggleConfirmation(confirmShared, discoveryChanged && shared);
  }
}

// A model profile's provider, as last saved on the Providers page. A saved
// profile keeps its provider; a new one has a choice of them.
function providerOf(row) {
  const field = row.querySelector("form").elements.namedItem("provider_id");
  if (row.dataset.providerLabel !== undefined) {
    return { id: field.value, name: row.dataset.providerLabel, method: row.dataset.providerMethod };
  }
  const chosen = field.selectedOptions[0];
  if (!chosen?.value) return { id: "", name: "" };
  return { id: chosen.value, name: chosen.dataset.name ?? chosen.textContent, method: chosen.dataset.methodLabel };
}

// Shows what matters about a profile's provider, and links to it.
function updateProviderFacts(row) {
  const facts = row.querySelector("[data-provider-facts]");
  if (!facts) return;
  const provider = providerOf(row);
  // A provider that has been deleted has no method.
  facts.hidden = !provider.method;
  const link = facts.querySelector("[data-item-link]");
  link.dataset.itemId = provider.id;
  link.textContent = row.dataset.id ? provider.name : `View ${provider.name}`;
  // A new profile's provider choices already name the method.
  const method = facts.querySelector("[data-provider-method-fact]");
  if (method) method.textContent = provider.method ?? "";
  const key = facts.querySelector("[data-key-fact]");
  if (key.dataset.keyFact !== provider.id && row.querySelector("[data-key-entry]")) {
    delete row.querySelector("[data-key-entry]").dataset.open;
    setKeyEntryStatus(row, "");
  }
  key.dataset.keyFact = provider.id;
}

// The API keys page knows which keys are saved.
function updateKeyFacts() {
  const keys = document.getElementById("api-keys");
  for (const fact of document.querySelectorAll("[data-key-fact]")) {
    const status = document.getElementById(`keys-item-${fact.dataset.keyFact}`)?.dataset.keyStatus;
    fact.textContent = status ?? (keys ? "Key status unavailable" : "Checking key…");
    fact.toggleAttribute("data-saved", status === "Key saved");
    updateKeyEntry(fact.closest("[data-draft-row]"), status);
  }
}

// A missing key can be added in a profile's or provider's editor. The field
// there is another view of the one on the API keys page, which holds the draft
// and is what gets sent.
function keyForm(row) {
  const id = row.querySelector("[data-key-fact]").dataset.keyFact;
  return document.getElementById(`keys-item-${id}`)?.querySelector("[data-key-form]");
}

function updateKeyEntry(row, status) {
  const entry = row?.querySelector("[data-key-entry]");
  if (!entry) return;
  const missing = status === "No key saved";
  if (status === "Key saved") {
    delete entry.dataset.open;
    entry.dataset.hadKey = "true";
  } else if (missing && entry.dataset.hadKey) {
    // The key was deleted, so an earlier "API key saved." no longer applies.
    delete entry.dataset.hadKey;
    setKeyEntryStatus(row, "");
  }
  const open = missing && entry.dataset.open === "true";
  entry.hidden = !open;
  row.querySelector("[data-key-add]").hidden = !missing || open;
  const input = entry.querySelector("[data-key-input]");
  const typed = keyForm(row)?.elements.namedItem("api_key").value ?? "";
  if (input.value !== typed) input.value = typed;
  const saving = collectionIsSaving();
  for (const control of [input, entry.querySelector("[data-key-save]"), entry.querySelector("[data-key-cancel]")]) {
    control.disabled = saving;
  }
}

function setKeyEntryStatus(row, text, error = false) {
  const status = row.querySelector("[data-key-entry-status]");
  status.textContent = text;
  status.toggleAttribute("data-error", error);
}

// Where the API keys page reports a failed save of one key.
function keyErrors(panel) {
  return [
    document.getElementById(panel)?.querySelector("[data-key-error]"),
    document.getElementById("api-keys-status")?.firstElementChild,
  ].filter(Boolean);
}

async function saveKeyEntry(row) {
  if (collectionIsSaving()) return;
  const input = row.querySelector("[data-key-input]");
  const provider = row.querySelector("[data-key-fact]").dataset.keyFact;
  const form = keyForm(row);
  if (!form || !input.value) {
    setKeyEntryStatus(row, "Enter an API key.", true);
    input.focus();
    return;
  }
  const panel = form.closest("[data-key-panel]").id;
  const earlier = keyErrors(panel);
  setKeyEntryStatus(row, "Saving...");
  const saved = await submitAndWait(form);
  // Meanwhile the list may have reloaded, or another provider been chosen.
  row = document.getElementById(row.id);
  if (row?.querySelector("[data-key-fact]").dataset.keyFact !== provider) return;
  if (saved) {
    delete row.querySelector("[data-key-entry]").dataset.open;
    setKeyEntryStatus(row, "API key saved.");
  } else {
    // Without a reply, only messages from before are there.
    const error = keyErrors(panel).find((element) => !earlier.includes(element));
    setKeyEntryStatus(row, error?.textContent.trim() || "Could not confirm the save. Check the key's status before trying again.", true);
  }
  updateManagementDrafts();
  // The controls were disabled meanwhile, which drops the keyboard focus.
  if (!row.hidden && document.activeElement === document.body) {
    row.querySelector(saved ? "[data-item-link]" : "[data-key-input]").focus();
  }
}

// Before the drafts are updated, which copies the other way.
document.addEventListener("input", (event) => {
  if (!event.target.matches?.("[data-key-input]")) return;
  const row = event.target.closest("[data-draft-row]");
  keyForm(row).elements.namedItem("api_key").value = event.target.value;
  setKeyEntryStatus(row, "");
}, true);

document.addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || !event.target.matches?.("[data-key-input]")) return;
  event.preventDefault();
  saveKeyEntry(event.target.closest("[data-draft-row]"));
});

document.addEventListener("click", (event) => {
  const button = event.target.closest?.("[data-key-add], [data-key-save], [data-key-cancel]");
  if (!button) return;
  const row = button.closest("[data-draft-row]");
  if (button.matches("[data-key-save]")) {
    saveKeyEntry(row);
    return;
  }
  const entry = row.querySelector("[data-key-entry]");
  const adding = button.matches("[data-key-add]");
  entry.dataset.open = String(adding);
  if (!adding) keyForm(row).elements.namedItem("api_key").value = "";
  setKeyEntryStatus(row, "");
  updateManagementDrafts();
  row.querySelector(adding ? "[data-key-input]" : "[data-key-add]").focus();
});

// The line under a model profile's or provider's name in the list.
function itemSummary(row) {
  const elements = row.querySelector("form").elements;
  const model = elements.namedItem("model_id");
  if (!model) {
    // A new provider cannot have profiles yet.
    const count = Number(row.dataset.providerProfiles || 0);
    return [elements.namedItem("interaction_method").selectedOptions[0]?.textContent,
      row.dataset.id ? `${count} ${count === 1 ? "profile" : "profiles"}` : ""].filter(Boolean).join(" · ");
  }
  return [providerOf(row).name, model.value.trim()].filter(Boolean).join(" · ");
}

function updateManagementDrafts() {
  for (const list of document.querySelectorAll("[data-management-list]")) {
    for (const row of list.querySelectorAll("[data-draft-row]")) {
      const option = optionFor(row);
      option.querySelector("[data-row-label]").textContent = row.dataset.deleted === "true" ?
        row.dataset.rowName : row.querySelector("form").elements.namedItem("name").value.trim() || "Unnamed item";
      option.querySelector("[data-option-deleted]").hidden = row.dataset.deleted !== "true";
      const revert = row.querySelector("[data-revert-item]");
      if (revert) {
        revert.disabled = Boolean(list.closest('[aria-busy="true"]')) || !formHasChanges(row.querySelector("form"));
      }
      updateProviderFacts(row);
      const summary = option.querySelector("[data-item-summary]");
      if (summary) {
        summary.textContent = itemSummary(row);
        summary.hidden = row.dataset.deleted === "true";
      }
      option.querySelector("[data-dirty-marker]").hidden =
        row.dataset.deleted !== "true" && !formHasChanges(row.querySelector("form"));
    }
    for (const row of list.querySelectorAll("[data-draft-row]")) updateProviderConfirmations(row);
  }
  const adding = document.getElementById("new-provider-dialog");
  if (adding) updateProviderConfirmations(adding);
  // Saving or deleting a key replaces only its editor, not its list entry.
  for (const panel of document.getElementById("api-keys")?.querySelectorAll("[data-credential-id]") ?? []) {
    const option = optionFor(panel);
    option.querySelector("[data-item-summary]").textContent = panel.dataset.keyStatus;
    option.querySelector("[data-dirty-marker]").hidden = typedKeyForms(panel).length === 0;
  }
  updateKeyFacts();
  const unassigned = document.getElementById("keys-item-unassigned");
  // Not its checkboxes: this also runs before a click on Toggle all is handled.
  if (unassigned) updateUnassignedDelete(unassigned);
  document.dispatchEvent(new Event("settings-drafts"));
}

function updateUnassignedKeys(section) {
  const keys = Array.from(section.querySelectorAll("[data-unassigned-key]"));
  const selected = keys.filter((key) => key.checked).length;
  const toggleAll = section.querySelector("[data-unassigned-toggle-all]");
  if (toggleAll) {
    toggleAll.checked = keys.length > 0 && selected === keys.length;
    toggleAll.indeterminate = selected > 0 && selected < keys.length;
  }
  updateUnassignedDelete(section);
}

function updateUnassignedDelete(section) {
  const remove = section.querySelector("[data-unassigned-delete]");
  if (!remove) return;
  remove.disabled = Boolean(section.closest('[aria-busy="true"]')) ||
    !Array.from(section.querySelectorAll("[data-unassigned-key]")).some((key) => key.checked);
}

function addManagementRow(list) {
  const rows = Array.from(list.querySelectorAll("[data-draft-row]"));
  const names = new Set(rows.filter((row) => row.dataset.deleted !== "true")
    .map((row) => row.querySelector("form").elements.namedItem("name").value.trim().toLowerCase()));
  let number = Number(list.dataset.nextDraft || 1);
  while (names.has(`new ${number}`)) number++;
  list.dataset.nextDraft = String(number + 1);
  const row = list.querySelector("[data-new-row]").content.firstElementChild.cloneNode(true);
  const item = list.querySelector("[data-new-option]").content.firstElementChild.cloneNode(true);
  const elements = [row, item].flatMap((root) => [root, ...root.querySelectorAll("*")]);
  const ids = new Map();
  for (const element of elements) {
    const id = element.id;
    if (!id) continue;
    element.id = id.startsWith("new-") ? id.replace("new-", `new-${number}-`) : `${id}-${number}`;
    ids.set(id, element.id);
  }
  // Keep labels, help popovers and HTMX targets scoped to this draft's controls.
  for (const element of elements) {
    for (const attribute of ["for", "popovertarget", "aria-describedby", "aria-labelledby", "aria-controls", "hx-target"]) {
      const value = element.getAttribute(attribute);
      if (value) element.setAttribute(attribute, value.split(" ").map((reference) =>
        reference.startsWith("#") ? `#${ids.get(reference.slice(1)) || reference.slice(1)}` :
          ids.get(reference) || reference).join(" "));
    }
  }
  const form = row.querySelector("form");
  form.setAttribute("data-unsaved", "");
  const name = form.elements.namedItem("name");
  name.value = name.defaultValue = row.dataset.rowName = `new ${number}`;
  form.dataset.previousPresetName = name.value;
  const draftNumber = form.elements.namedItem("draft_number");
  if (draftNumber) draftNumber.value = String(number);
  list.querySelector(".management-rows").append(row);
  list.querySelector("[data-item-list]").append(item);
  showRow(row);
  htmx.process(row);
  updateManagementDrafts();
  name.focus();
  name.select();
  return row;
}

const draftFields = {
  personas: ["name", "persona_text"],
  providers: ["name", "notes", "interaction_method", "url", "discovery_url", "discovery_protocol",
    "confirm_connection_change", "confirm_external", "confirm_shared"],
  models: ["provider_id", "name", "model_id", "context_window_tokens", "max_output_tokens", "reasoning_mode",
    "input_per_million", "cached_input_per_million", "output_per_million"],
};

function draftValues(kind, form) {
  const data = new FormData(form);
  const values = {};
  for (const name of draftFields[kind]) {
    if (name.startsWith("confirm_")) values[name] = data.has(name);
    else if (name.endsWith("_tokens")) values[name] = Number(data.get(name));
    else if (name.endsWith("_per_million")) {
      const raw = data.get(name);
      values[name] = raw === null || String(raw).trim() === "" ? null : Number(raw);
    }
    else values[name] = data.get(name) ?? "";
  }
  return values;
}

function reportInvalid(form) {
  // A closed section would keep the browser from pointing at the field.
  for (const control of form.querySelectorAll(":invalid")) control.closest("details")?.setAttribute("open", "");
  form.reportValidity();
}

function managementDraft(list) {
  const kind = list.dataset.managementKind;
  const rows = [];
  for (const row of list.querySelectorAll("[data-draft-row]")) {
    const form = row.querySelector("form");
    const deleted = row.dataset.deleted === "true";
    if (!deleted && !form.checkValidity()) {
      showRow(row);
      reportInvalid(form);
      return null;
    }
    rows.push({ id: row.dataset.id, deleted, ...draftValues(kind, form) });
  }
  return { kind, baseline: list.dataset.baseline, rows };
}

document.addEventListener("click", (event) => {
  const target = event.target;
  if (!(target instanceof Element)) return;
  if (target.closest("[data-management-add]")) {
    addManagementRow(target.closest("[data-management-list]"));
    return;
  }
  const chosen = target.closest("[data-item-option]");
  if (chosen) {
    showRow(document.getElementById(chosen.getAttribute("aria-controls")));
    return;
  }
  const row = target.closest("[data-draft-row]");
  if (!row) return;
  const form = row.querySelector("form");
  if (target.closest("[data-revert-item]")) {
    if (!window.confirm(`Discard the unsaved changes to "${row.dataset.rowName}"?`)) return;
    form.reset();
    // The button is disabled now, which would strand the keyboard.
    form.elements.namedItem("name").focus();
  } else if (target.closest("[data-stage-delete]")) {
    if (!row.dataset.id) {
      const list = row.closest("[data-management-list]");
      const index = Array.from(list.querySelectorAll("[data-draft-row]")).indexOf(row);
      optionFor(row).remove();
      row.remove();
      const rows = list.querySelectorAll("[data-draft-row]");
      const neighbor = rows[index] ?? rows[index - 1];
      if (neighbor) showRow(neighbor);
      list.querySelector("[data-management-add]").focus();
      updateManagementDrafts();
      return;
    }
    form.reset();
    form.hidden = true;
    row.dataset.deleted = "true";
    const deleted = row.querySelector("[data-deleted-row]");
    deleted.querySelector("[data-deleted-label]").textContent = row.dataset.rowName;
    deleted.hidden = false;
    deleted.querySelector("button").focus();
  } else if (target.closest("[data-undo-delete]")) {
    delete row.dataset.deleted;
    form.reset();
    row.querySelector("[data-deleted-row]").hidden = true;
    form.hidden = false;
    form.elements.namedItem("name").focus();
  } else if (target.closest("[data-duplicate-profile], [data-duplicate-persona], [data-duplicate-provider]")) {
    const destination = addManagementRow(row.closest("[data-management-list]"));
    const newForm = destination.querySelector("form");
    for (const control of form.elements) {
      const copy = control.name && newForm.elements.namedItem(control.name);
      // Approvals to send credentials are given again for the new provider.
      if (copy && copy.type !== "hidden" && !control.name.startsWith("confirm_")) copy.value = control.value;
    }
    // Custom discovery settings may need approval, which is inside the section.
    if (newForm.elements.namedItem("discovery_url")?.value) newForm.querySelector("details")?.setAttribute("open", "");
    newForm.elements.namedItem("name").value += " (copy)";
    newForm.elements.namedItem("name").focus();
  }
  updateManagementDrafts();
});

// Only Apply saves the rows; Enter in a field must not, or it would save every
// page while the player is still editing.
document.addEventListener("submit", (event) => {
  if (!event.target.matches?.("[data-draft-form]")) return;
  event.preventDefault();
}, true);

document.addEventListener("input", updateManagementDrafts);
document.addEventListener("change", updateManagementDrafts);

document.addEventListener("change", (event) => {
  const target = event.target;
  if (target.matches?.("[data-unassigned-toggle-all]")) {
    const section = target.closest("[data-unassigned-keys]");
    if (!section) return;
    for (const key of section.querySelectorAll("[data-unassigned-key]")) key.checked = target.checked;
    updateUnassignedKeys(section);
  } else if (target.matches?.("[data-unassigned-key]")) {
    const section = target.closest("[data-unassigned-keys]");
    if (section) updateUnassignedKeys(section);
  }
});

// The collection pages of the Settings window (Personas, Model profiles,
// Providers and API keys). Each element marked data-collection holds one
// server-rendered list; settings.js decides which page shows and when to save.
// What to call when each save ends, by form until its request starts, and then
// by request: htmx replaces ctx.sourceElement when the saved list is swapped in.
const savesInProgress = new Map();
// Revisions that arrived during a save, to compare once it has finished.
let postponedRevisions = null;
let latestRevisions = null;

function collectionElement(page) {
  return document.getElementById(`settings-${page}`);
}

function collectionHasDrafts(page) {
  const element = collectionElement(page);
  const list = element?.querySelector("[data-management-list]");
  if (list) return managementHasChanges(list);
  return typedKeyForms(element).length > 0;
}

// A key that was typed but not saved yet counts as an unsaved change.
function typedKeyForms(element) {
  return Array.from(element?.querySelectorAll("[data-key-form]") ?? [])
    .filter((form) => form.elements.namedItem("api_key").value !== "");
}

function collectionIsSaving() {
  return savesInProgress.size > 0;
}

// Loads a list again. A quiet refresh gives way to edits made meanwhile.
function loadCollection(page, quiet) {
  const element = collectionElement(page);
  const current = element.querySelector("[data-revision]");
  element.dataset.refresh = quiet ? "quiet" : "forced";
  return htmx.ajax("GET", element.dataset.url, {
    source: element,
    target: current || element,
    swap: current ? "outerHTML" : "innerHTML",
  });
}

function setCollectionStatus(page, text) {
  const status = collectionElement(page).closest("[data-page]")?.querySelector("[data-collection-status]");
  if (status && status.textContent !== text) status.textContent = text;
}

// Brings each list up to date with the revisions the server reports.
function refreshCollections(revisions) {
  latestRevisions = revisions;
  if (collectionIsSaving()) {
    postponedRevisions = revisions;
    return;
  }
  for (const [page, revision] of Object.entries(revisions)) {
    const current = collectionElement(page).querySelector("[data-revision]");
    if (current?.dataset.revision === revision) {
      setCollectionStatus(page, "");
    } else if (!current || page === "keys" || !collectionHasDrafts(page)) {
      loadCollection(page, true);
    } else {
      adoptOutsideChanges(page, current, revisions);
    }
  }
}

// Edits stay valid when only something the list shows about another page
// changed: the providers and currency for profiles, the number of profiles for
// providers. The same goes for providers that were only added, as the New
// provider dialog does. Take that over instead of making the player start again.
async function adoptOutsideChanges(page, list, revisions) {
  let fresh;
  try {
    const response = await fetch(collectionElement(page).dataset.url, {
      headers: { "HX-Request": "true" }, cache: "no-store",
    });
    if (!response.ok) throw new Error(response.statusText);
    fresh = new DOMParser().parseFromString(await response.text(), "text/html")
      .querySelector("[data-management-list]");
  } catch {
    setCollectionStatus(page, "Could not check for changes made elsewhere. Your edits are still here.");
    return;
  }
  if (!fresh || !list.isConnected) return;
  if (collectionIsSaving()) {
    postponedRevisions ??= revisions;
    return;
  }
  const edited = ({ dataset }) => {
    // The baseline of the profiles also holds the providers they refer to.
    if (page === "models") return JSON.stringify(JSON.parse(dataset.baseline)[0]);
    if (page !== "providers") return dataset.baseline;
    const known = JSON.parse(list.dataset.baseline).map((provider) => provider.id);
    return JSON.stringify(JSON.parse(dataset.baseline).filter((provider) => known.includes(provider.id)));
  };
  if (edited(fresh) !== edited(list)) {
    setCollectionStatus(page, "This list was changed elsewhere. Your edits cannot be saved; choose Revert page to load the saved list.");
    return;
  }
  if (page === "models") adoptProviders(list, fresh);
  if (page === "providers") {
    adoptAddedProviders(list, fresh);
    adoptProfileCounts(list, fresh);
  }
  list.dataset.baseline = fresh.dataset.baseline;
  list.dataset.revision = fresh.dataset.revision;
  setCollectionStatus(page, "");
  updateManagementDrafts();
}

function matchingRows(list, fresh) {
  const rows = Array.from(list.querySelectorAll("[data-draft-row]"));
  return Array.from(fresh.querySelectorAll("[data-draft-row]"))
    .map((row) => [rows.find((own) => own.dataset.id === row.dataset.id), row])
    .filter(([own]) => own);
}

function adoptAddedProviders(list, fresh) {
  const own = new Map(Array.from(list.querySelectorAll("[data-draft-row]"), (row) => [row.dataset.id, row]));
  let previous = null;
  for (const row of fresh.querySelectorAll("[data-draft-row]")) {
    let current = own.get(row.dataset.id);
    if (!current) {
      current = document.importNode(row, true);
      const option = document.importNode(optionFor(row), true);
      current.hidden = true;
      option.setAttribute("aria-selected", "false");
      option.setAttribute("tabindex", "-1");
      if (previous) {
        optionFor(previous).after(option);
        previous.after(current);
      } else {
        list.querySelector("[data-item-list]").prepend(option);
        list.querySelector(".management-rows").prepend(current);
      }
      htmx.process(current);
    }
    previous = current;
  }
}

function adoptProfileCounts(list, fresh) {
  for (const [own, row] of matchingRows(list, fresh)) {
    own.dataset.providerProfiles = row.dataset.providerProfiles;
  }
}

function adoptProviders(list, fresh) {
  const freshTemplate = fresh.querySelector("[data-new-row]");
  const providers = freshTemplate.content.querySelector('select[name="provider_id"]');
  for (const select of list.querySelectorAll('select[name="provider_id"]')) {
    const selected = select.value;
    const options = Array.from(providers.options, (option) => document.importNode(option, true));
    if (selected && !options.some((option) => option.value === selected)) {
      const missing = new Option("Deleted provider (choose another)", selected);
      options.push(missing);
    }
    select.replaceChildren(...options);
    select.value = selected;
  }
  list.querySelector("[data-new-row]").replaceWith(document.importNode(freshTemplate, true));
  for (const [own, row] of matchingRows(list, fresh)) {
    own.dataset.providerLabel = row.dataset.providerLabel;
    own.dataset.providerMethod = row.dataset.providerMethod;
    for (const name of ["interaction_method", "url"]) {
      own.querySelector(`[name="${name}"]`).value = row.querySelector(`[name="${name}"]`).value;
    }
  }
  const note = fresh.querySelector(".token-price-note") || freshTemplate.content.querySelector(".token-price-note");
  for (const own of list.querySelectorAll(".token-price-note")) own.textContent = note.textContent;
}

// Drops all edits. Before the window closes, the lists are emptied at once so
// that nothing counts as unsaved while they load again.
function revertCollection(page, closing = false) {
  setCollectionStatus(page, "");
  if (closing) collectionElement(page).replaceChildren();
  return loadCollection(page, false);
}

function submitAndWait(form) {
  return new Promise((resolve) => {
    savesInProgress.set(form, resolve);
    form.requestSubmit();
  });
}

// Saves a page's edits; resolves to whether all of them were saved.
async function saveCollection(page) {
  if (collectionIsSaving()) return false;
  const list = collectionElement(page).querySelector("[data-management-list]");
  if (!list) {
    for (const form of typedKeyForms(collectionElement(page))) {
      if (!(await submitAndWait(form))) return false;
    }
    return true;
  }
  const draft = managementDraft(list);
  if (!draft) return false;
  const form = list.querySelector("[data-management-save]");
  form.elements.namedItem("draft").value = JSON.stringify(draft);
  return submitAndWait(form);
}

function collectionIsValid(page) {
  const element = collectionElement(page);
  return typedKeyForms(element).every((form) => form.checkValidity()) &&
    Array.from(element.querySelectorAll("[data-draft-row]")).every((row) =>
      row.dataset.deleted === "true" || row.querySelector("form").checkValidity());
}

// Moves to the first invalid value, or else to the server's error message.
function reportCollectionProblem(page) {
  const element = collectionElement(page);
  const list = element.querySelector("[data-management-list]");
  if (!collectionIsValid(page)) {
    if (list) managementDraft(list);
    else typedKeyForms(element).every((form) => form.reportValidity());
    return;
  }
  // Another key can still show an older error; the one that failed is selected.
  const errors = Array.from(element.querySelectorAll("[data-management-error], [data-key-error]"))
    .filter((item) => item.textContent.trim());
  (errors.find((item) => !item.closest("[data-key-panel]")?.hidden) ?? errors[0])?.focus();
}

let savedView = null;
document.addEventListener("htmx:before:request", (event) => {
  const ctx = event.detail.ctx;
  const source = ctx.sourceElement;
  const resolve = savesInProgress.get(source);
  // Every API key change counts: a save started meanwhile would be dropped.
  if (resolve || source?.matches?.("#api-keys form")) {
    savesInProgress.delete(source);
    savesInProgress.set(ctx, resolve ?? (() => {}));
    source.closest("[data-collection]")?.setAttribute("aria-busy", "true");
    updateManagementDrafts();
  }
});
document.addEventListener("htmx:before:swap", (event) => {
  const ctx = event.detail.ctx;
  const target = managementRequestTarget(ctx);
  const collection = ctx.sourceElement?.matches?.("[data-collection]") ? ctx.sourceElement : null;
  const quiet = collection?.dataset.refresh === "quiet";
  // Typed keys are carried over to the new list instead. But replacing the list
  // during a save would detach the forms being sent, and an error has no list.
  if (quiet && collection.dataset.collection === "keys") {
    if (collectionIsSaving()) {
      event.preventDefault();
      postponedRevisions ??= latestRevisions;
      return;
    }
    if (ctx.response.status >= 400 && collectionHasDrafts("keys")) {
      event.preventDefault();
      setCollectionStatus("keys", "Could not update this list. The keys you typed are still here.");
      return;
    }
    setCollectionStatus("keys", "");
  }
  if (quiet && collection.dataset.collection !== "keys" && collectionHasDrafts(collection.dataset.collection)) {
    event.preventDefault();
    return;
  }
  if (collection && ctx.response.status >= 400 &&
      !new DOMParser().parseFromString(ctx.text || "", "text/html").querySelector("[data-revision]")) {
    event.preventDefault();
    setCollectionStatus(collection.dataset.collection, "Could not load this page. Close and reopen Settings to try again.");
    return;
  }
  if (!target?.matches?.("[data-revision], [data-credential-id]")) return;
  const rows = target.hasAttribute("data-credential-id") ? [target] :
    Array.from(target.querySelectorAll(editorSelector));
  savedView = {
    target,
    selected: rows.findIndex((row) => !row.hidden),
    focus: target.contains(document.activeElement) ? document.activeElement.id : "",
    scroll: document.querySelector(".settings-main")?.scrollTop,
    rows: rows.map((row) => ({
      id: row.dataset.id ?? row.id,
      name: row.querySelector('[name="name"]')?.value.trim(),
      // Only Revert page drops typed keys when the whole list is replaced.
      typedKey: target.id === "api-keys" && (!collection || quiet) ? row.querySelector('[name="api_key"]')?.value : "",
      open: Array.from(row.querySelectorAll("details")).map((details) => details.open),
      addingKey: row.querySelector("[data-key-entry]")?.dataset.open,
    })),
  };
});

document.addEventListener("htmx:after:swap", (event) => {
  const ctx = event.detail.ctx;
  const target = managementRequestTarget(ctx);
  if (target?.matches?.("[data-management-error]") || target?.id === "api-keys-status") {
    (target.querySelector("[data-key-error]") || target).focus();
  }
  if (!savedView || !target?.id || !target.matches("[data-revision], [data-credential-id]")) return;
  const view = savedView;
  const current = document.getElementById(target.id);
  if (current && current !== view.target) {
    const rows = current.hasAttribute("data-credential-id") ? [current] :
      Array.from(current.querySelectorAll(editorSelector));
    if (current.hasAttribute("data-credential-id")) current.hidden = view.target.hidden;
    for (const row of rows) {
      const previous = view.rows.find((old) =>
        old.id ? old.id === (row.dataset.id ?? row.id) :
          old.name && old.name === row.dataset.rowName);
      Array.from(row.querySelectorAll("details")).forEach((details, index) => {
        details.open = previous?.open[index] ?? false;
      });
      if (previous?.addingKey) row.querySelector("[data-key-entry]").dataset.open = previous.addingKey;
      if (previous?.typedKey) row.querySelector('[name="api_key"]').value = previous.typedKey;
    }
    // Stay on the same item. If it is gone, use the next one that remains, or
    // else the nearest one before it.
    if (view.selected >= 0 && rows.length) {
      const candidates = [...view.rows.slice(view.selected), ...view.rows.slice(0, view.selected).reverse()];
      const find = (old) => rows.find((row) =>
        old.id ? (row.dataset.id ?? row.id) === old.id : row.dataset.rowName === old.name);
      showRow(candidates.map(find).find(Boolean) ?? rows[0]);
    }
    // Shows the key fields again, so that one of them can get the focus back.
    updateKeyFacts();
    const main = document.querySelector(".settings-main");
    if (main) main.scrollTop = view.scroll;
  }
  savedView = null;
  if (ctx.response.status >= 400) {
    if (current?.hasAttribute("data-credential-id")) showRow(current);
    // An error about a key that is no longer listed is shown above the list.
    (current?.querySelector("[data-management-error], [data-key-error]") ??
      (target.hasAttribute("data-credential-id") ? document.getElementById("api-keys-status") : null))?.focus();
  } else if (ctx.sourceElement?.matches?.("[data-collection]")) {
    // A refresh must not move the keyboard focus.
    if (view.focus) document.getElementById(view.focus)?.focus();
  } else if (current?.hasAttribute("data-credential-id")) {
    current.querySelector("[data-key-message]")?.focus();
  } else if (current?.id === "api-keys") {
    document.getElementById("api-keys-status")?.focus();
  }
});
document.addEventListener("htmx:finally:request", (event) => {
  const ctx = event.detail.ctx;
  const resolve = savesInProgress.get(ctx);
  if (!resolve) return;
  endSave(ctx);
  resolve(ctx.response?.status >= 200 && ctx.response.status < 300);
});

function endSave(key) {
  savesInProgress.delete(key);
  for (const element of document.querySelectorAll("[data-collection][aria-busy]")) element.removeAttribute("aria-busy");
  updateManagementDrafts();
  if (postponedRevisions && !collectionIsSaving()) {
    const revisions = postponedRevisions;
    postponedRevisions = null;
    refreshCollections(revisions);
  }
}

// The New provider dialog, opened from a new model profile. It saves at once,
// because a profile can only refer to a saved provider.
function openNewProvider(row) {
  const dialog = document.getElementById("new-provider-dialog");
  if (dialog.dataset.saving) return;
  const form = dialog.querySelector("form");
  form.reset();
  delete form.dataset.previousPresetName;
  for (const details of form.querySelectorAll("details")) details.open = false;
  form.querySelector("[data-new-provider-error]").textContent = "";
  dialog.dataset.row = row.id;
  updateProviderConfirmations(dialog);
  dialog.showModal();
}

async function saveNewProvider(dialog) {
  if (dialog.dataset.saving || collectionIsSaving()) return;
  const form = dialog.querySelector("form");
  if (!form.checkValidity()) {
    reportInvalid(form);
    return;
  }
  const error = form.querySelector("[data-new-provider-error]");
  const buttons = form.querySelectorAll(".settings-dialog-actions button");
  const values = { id: "", ...draftValues("providers", form) };
  const label = form.elements.namedItem("interaction_method").selectedOptions[0].textContent;
  error.textContent = "";
  for (const button of buttons) button.disabled = true;
  dialog.dataset.saving = "true";
  savesInProgress.set(dialog, () => {});
  updateManagementDrafts();
  let reply;
  try {
    const response = await fetch("/management/providers/new", {
      method: "POST", body: new URLSearchParams({ draft: JSON.stringify(values) }),
    });
    reply = await response.json();
  } catch {
    reply = { id: "", error: "Could not confirm the save. Check the Providers page before trying again." };
  }
  endSave(dialog);
  if (reply.id) await chooseNewProvider(dialog.dataset.row, reply.id, values, label);
  for (const button of buttons) button.disabled = false;
  delete dialog.dataset.saving;
  if (reply.id) {
    dialog.close();
    document.getElementById(dialog.dataset.row)?.querySelector('select[name="provider_id"]').focus();
    return;
  }
  // A browser can let a second Esc close it anyway.
  if (!dialog.open) dialog.showModal();
  error.textContent = reply.error;
  // The approval it may ask for is inside the section.
  const approval = form.querySelector('[name="confirm_external"]');
  if (!approval.closest("label").hidden) approval.closest("details").open = true;
  error.focus();
}

async function chooseNewProvider(rowId, id, values, label) {
  const row = document.getElementById(rowId);
  if (!row) return;
  const select = row.querySelector('select[name="provider_id"]');
  const option = new Option(`${values.name.trim()} — ${label}`, id);
  Object.assign(option.dataset, {
    name: values.name.trim(), method: values.interaction_method, methodLabel: label, url: values.url,
  });
  select.append(option);
  select.value = id;
  // Brings the list up to date with the saved providers, so that it can be applied.
  await adoptOutsideChanges("models", row.closest("[data-management-list]"), latestRevisions);
  select.dispatchEvent(new Event("change", { bubbles: true }));
}

document.addEventListener("click", (event) => {
  const open = event.target.closest?.("[data-new-provider]");
  if (open) openNewProvider(open.closest("[data-draft-row]"));
  else if (event.target.closest?.("[data-new-provider-cancel]")) event.target.closest("dialog").close();
});

document.addEventListener("submit", (event) => {
  if (!event.target.matches?.("[data-new-provider-form]")) return;
  event.preventDefault();
  saveNewProvider(event.target.closest("dialog"));
});

// Esc must not hide the result of a save. This event does not bubble.
document.addEventListener("cancel", (event) => {
  if (event.target.id === "new-provider-dialog" && event.target.dataset.saving) event.preventDefault();
}, true);
document.addEventListener("htmx:error", (event) => {
  if (event.detail.error?.name === "AbortError") return;
  const source = event.detail.ctx?.sourceElement;
  if (source?.matches?.("[data-collection]")) {
    setCollectionStatus(source.dataset.collection, "Could not load this page. Close and reopen Settings to try again.");
  } else if (savesInProgress.has(event.detail.ctx)) {
    const page = source.closest("[data-collection]")?.dataset.collection;
    if (page) setCollectionStatus(page, "Could not confirm the change. Your edits are still here; check the saved values before trying again.");
  }
});
document.addEventListener("htmx:after:swap", updateManagementDrafts);

function loadProviderPresets() {
  providerPresetsPromise ??= fetch("/api/provider-presets", { cache: "no-store" }).then(
    (response) => {
      if (!response.ok) {
        throw new Error(response.statusText);
      }
      return response.json();
    },
  );
  return providerPresetsPromise;
}

function field(form, selector) {
  return form.querySelector(selector);
}

function clearModelPickerSelection(picker) {
  picker.querySelector("[data-configuration-model]").removeAttribute("aria-activedescendant");
  for (const option of picker.querySelectorAll('[role="option"]')) {
    option.setAttribute("aria-selected", "false");
  }
}

function resetModelPicker(picker) {
  picker.dataset.generation = String(Number(picker.dataset.generation || 0) + 1);
  htmx.trigger(picker.querySelector("[data-model-suggestions-toggle]"), "htmx:abort");
  const popup = picker.querySelector("[data-model-suggestions]");
  if (popup.matches(":popover-open")) popup.hidePopover();
  picker.querySelector("[data-model-suggestions-result]").dataset.state = "unloaded";
  picker.querySelector("[data-model-suggestions-message]").textContent =
    "Open suggestions to load models. Manual entry is always available.";
  picker.querySelector("[data-model-suggestions-message]").setAttribute("role", "status");
  picker.querySelector("[data-configuration-models]").replaceChildren();
  clearModelPickerSelection(picker);
}

function requestModelSuggestions(picker, retry = false) {
  const state = picker.querySelector("[data-model-suggestions-result]").dataset.state;
  if (state === "loading" || !retry && state !== "unloaded") return;
  htmx.trigger(picker.querySelector("[data-model-suggestions-toggle]"), "model-suggestions");
}

function failModelSuggestions(picker) {
  picker.querySelector("[data-model-suggestions-result]").dataset.state = "failed";
  const status = picker.querySelector("[data-model-suggestions-message]");
  status.textContent = "Could not load model suggestions. Enter a model ID manually or choose Refresh to try again.";
  status.setAttribute("role", "alert");
  const list = picker.querySelector("[data-configuration-models]");
  const retry = document.createElement("button");
  retry.type = "button";
  retry.id = `${list.id}-refresh`;
  retry.setAttribute("role", "option");
  retry.setAttribute("aria-selected", "false");
  retry.setAttribute("tabindex", "-1");
  retry.setAttribute("data-model-refresh", "");
  retry.textContent = "Refresh";
  list.replaceChildren(retry);
  clearModelPickerSelection(picker);
}

function chooseModelSuggestion(picker, option) {
  if (option.hasAttribute("data-model-refresh")) {
    requestModelSuggestions(picker, true);
    picker.querySelector("[data-configuration-model]").focus();
    return;
  }
  const input = picker.querySelector("[data-configuration-model]");
  input.value = option.getAttribute("data-model-value");
  input.dispatchEvent(new Event("input", { bubbles: true }));
  picker.querySelector("[data-model-suggestions]").hidePopover();
  input.focus();
}

document.addEventListener("click", (event) => {
  const picker = event.target.closest?.("[data-model-picker]");
  if (!picker) return;
  const option = event.target.closest('[role="option"]');
  if (option) chooseModelSuggestion(picker, option);
  else if (event.target.closest("[data-model-suggestions-toggle]")) requestModelSuggestions(picker);
});

document.addEventListener("toggle", (event) => {
  if (!event.target.matches?.("[data-model-suggestions]")) return;
  const picker = event.target.closest("[data-model-picker]");
  picker.querySelector("[data-configuration-model]").setAttribute(
    "aria-expanded", String(event.newState === "open"));
  if (event.newState !== "open") clearModelPickerSelection(picker);
}, true);

document.addEventListener("input", (event) => {
  if (event.target.matches?.("[data-configuration-model]")) {
    clearModelPickerSelection(event.target.closest("[data-model-picker]"));
  }
});

document.addEventListener("keydown", (event) => {
  const picker = event.target.closest?.("[data-model-picker]");
  if (!picker || !event.target.matches("[data-configuration-model], [data-model-suggestions-toggle]")) return;
  const popup = picker.querySelector("[data-model-suggestions]");
  const input = picker.querySelector("[data-configuration-model]");
  const open = popup.matches(":popover-open");
  if (["ArrowDown", "ArrowUp"].includes(event.key)) {
    event.preventDefault();
    if (!open) picker.querySelector("[data-model-suggestions-toggle]").click();
    input.focus();
    const options = Array.from(picker.querySelectorAll('[role="option"]'));
    const selected = options.findIndex((option) => option.getAttribute("aria-selected") === "true");
    const index = selected < 0 ? (event.key === "ArrowDown" ? 0 : options.length - 1) :
      (selected + (event.key === "ArrowDown" ? 1 : -1) + options.length) % options.length;
    clearModelPickerSelection(picker);
    if (options[index]) {
      options[index].setAttribute("aria-selected", "true");
      input.setAttribute("aria-activedescendant", options[index].id);
      options[index].scrollIntoView({ block: "nearest" });
    }
  } else if (open && event.key === "Enter") {
    event.preventDefault();
    const selected = picker.querySelector('[aria-selected="true"]');
    if (selected) chooseModelSuggestion(picker, selected);
    else popup.hidePopover();
  } else if (open && event.key === "Escape") {
    event.preventDefault();
    popup.hidePopover();
    input.focus();
  } else if (open && event.key === "Tab") popup.hidePopover();
});

document.addEventListener("htmx:before:request", (event) => {
  const ctx = event.detail.ctx;
  if (!ctx.sourceElement?.hasAttribute("data-model-suggestions-toggle")) return;
  const picker = ctx.sourceElement.closest("[data-model-picker]");
  ctx.modelPickerGeneration = picker.dataset.generation || "0";
  picker.querySelector("[data-model-suggestions-result]").dataset.state = "loading";
  const status = picker.querySelector("[data-model-suggestions-message]");
  status.textContent = "Loading model suggestions...";
  status.setAttribute("role", "status");
  picker.querySelector("[data-configuration-models]").replaceChildren();
  clearModelPickerSelection(picker);
});

document.addEventListener("htmx:before:swap", (event) => {
  const ctx = event.detail.ctx;
  if (!ctx.sourceElement?.hasAttribute("data-model-suggestions-toggle")) return;
  const picker = ctx.sourceElement.closest("[data-model-picker]");
  if (ctx.modelPickerGeneration !== (picker.dataset.generation || "0")) {
    event.preventDefault();
    return;
  }
  const result = picker.querySelector("[data-model-suggestions-result]");
  if (ctx.response.status >= 400 || !new DOMParser().parseFromString(ctx.text || "", "text/html")
    .getElementById(result.id)) {
    event.preventDefault();
    failModelSuggestions(picker);
  }
});

document.addEventListener("htmx:error", (event) => {
  const ctx = event.detail.ctx;
  if (!ctx?.sourceElement?.hasAttribute("data-model-suggestions-toggle")) return;
  const picker = ctx.sourceElement.closest("[data-model-picker]");
  if (event.detail.error?.name === "AbortError" ||
      ctx.modelPickerGeneration !== undefined &&
      ctx.modelPickerGeneration !== (picker.dataset.generation || "0")) return;
  failModelSuggestions(picker);
});

document.addEventListener("htmx:finally:request", (event) => {
  const ctx = event.detail.ctx;
  if (!ctx.sourceElement?.hasAttribute("data-model-suggestions-toggle")) return;
  const picker = ctx.sourceElement.closest("[data-model-picker]");
  if (ctx.modelPickerGeneration === (picker.dataset.generation || "0") &&
      picker.querySelector("[data-model-suggestions-result]").dataset.state === "loading") {
    failModelSuggestions(picker);
  }
});

function applyProviderPreset(form, preset) {
  const nameInput = field(form, "[name=name]");
  if (!nameInput.value || nameInput.value === form.dataset.previousPresetName) {
    nameInput.value = preset.name;
  }
  form.dataset.previousPresetName = preset.name;
  field(form, "[data-configuration-method]").value = preset.adapter_kind;
  field(form, "[name=url]").value = preset.api_url;
  const discoveryUrl = field(form, "[name=discovery_url]");
  if (discoveryUrl) discoveryUrl.value = preset.discovery_url ?? "";
  const discoveryProtocol = field(form, "[name=discovery_protocol]");
  if (discoveryProtocol) discoveryProtocol.value = preset.discovery_protocol ?? "";
  const notes = field(form, "[name=notes]");
  if (notes) notes.value = preset.notes ?? "";
}

document.addEventListener("change", async (event) => {
  const target = event.target;
  const form = target.closest?.("[data-configuration-form]");
  if (!form) {
    return;
  }
  if (target.matches("[name=provider_id]")) {
    const picker = form.querySelector("[data-model-picker]");
    if (picker) resetModelPicker(picker);
    return;
  }
  if (!target.matches("[data-configuration-preset]")) return;

  let presets;
  try {
    presets = await loadProviderPresets();
  } catch {
    const status = field(form, '[role="alert"], [role="status"]');
    status.textContent = "Could not load built-in provider presets. Enter the connection details manually.";
    return;
  }

  if (target.matches("[data-configuration-preset]")) {
    if (target.value === "custom") {
      delete form.dataset.previousPresetName;
      return;
    }
    const preset = presets.find((item) => item.name === target.value);
    if (preset) {
      applyProviderPreset(form, preset);
      updateManagementDrafts();
    }
  }
});
