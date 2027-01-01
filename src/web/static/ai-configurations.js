let providerPresetsPromise = null;
let dismissManagementPopover;
let dismissFortressSettings;

function managementRequestTarget(ctx) {
  return typeof ctx.target === "string" ? document.querySelector(ctx.target) : ctx.target;
}

function formHasChanges(form, includeConfirmations = false, includeDisabled = false) {
  if (form.hasAttribute("data-unsaved")) return true;
  return Array.from(form.elements).some((control) => {
    if (!control.name || (!includeDisabled && control.disabled) ||
        (!includeConfirmations && control.hasAttribute("data-ignore-dirty"))) {
      return false;
    }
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

function markFormSaved(form) {
  for (const control of form.elements) {
    if (control instanceof HTMLInputElement) {
      if (["checkbox", "radio"].includes(control.type)) control.defaultChecked = control.checked;
      else control.defaultValue = control.value;
    } else if (control instanceof HTMLTextAreaElement) {
      control.defaultValue = control.value;
    } else if (control instanceof HTMLSelectElement) {
      const options = Array.from(control.options);
      const selected = options.map((option) => option.selected);
      options.forEach((option, index) => { option.defaultSelected = selected[index]; });
      options.forEach((option, index) => { option.selected = selected[index]; });
    }
  }
  form.removeAttribute("data-unsaved");
}

function managementHasChanges(list) {
  return Array.from(list.querySelectorAll("[data-draft-row]")).some((row) =>
    row.dataset.deleted === "true" || formHasChanges(row.querySelector("form"), false, true));
}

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
/// the model-list URL has a different origin from the chat connection, and the
/// shared-provider confirmation when discovery changed for a shared provider.
function updateProviderConfirmations(list) {
  for (const row of list.querySelectorAll("[data-draft-row]")) {
    const form = row.querySelector("form");
    if (!form?.elements?.namedItem) continue;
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
    }
    const discoveryUrl = form.elements.namedItem("discovery_url");
    const protocol = form.elements.namedItem("discovery_protocol");
    const confirmExternal = form.querySelector('[name="confirm_external"]');
    if (confirmExternal && discoveryUrl && url) {
      const external = discoveryUrl.value.trim() !== "" &&
        providerOrigin(discoveryUrl.value) !== providerOrigin(url.value);
      toggleConfirmation(confirmExternal, external);
    }
    const confirmShared = form.querySelector('[name="confirm_shared"]');
    if (confirmShared && discoveryUrl && protocol) {
      const discoveryChanged =
        (discoveryUrl.value ?? "") !== (row.dataset.discoveryUrl ?? "") ||
        (protocol.value ?? "") !== (row.dataset.discoveryProtocol ?? "");
      const shared = Number(row.dataset.providerProfiles || 0) > 1;
      toggleConfirmation(confirmShared, discoveryChanged && shared);
    }
  }
}

function updateManagementDrafts() {
  const list = document.getElementById("management-list");
  if (!list) return;
  for (const row of list.querySelectorAll("[data-draft-row]")) {
    if (row.dataset.deleted !== "true") {
      row.querySelector("[data-row-label]").textContent =
        row.querySelector("form").elements.namedItem("name").value.trim() || "Unnamed item";
    }
    row.querySelector("[data-dirty-marker]").hidden =
      row.dataset.deleted !== "true" && !formHasChanges(row.querySelector("form"), false, true);
  }
  const apply = list.querySelector("[data-management-apply]");
  if (list.closest('[aria-busy="true"]')) return;
  apply.disabled = !managementHasChanges(list);
  updateProviderConfirmations(list);
}

function updateUnassignedKeys(section) {
  const keys = Array.from(section.querySelectorAll("[data-unassigned-key]"));
  const selected = keys.filter((key) => key.checked).length;
  const toggleAll = section.querySelector("[data-unassigned-toggle-all]");
  if (toggleAll) {
    toggleAll.checked = keys.length > 0 && selected === keys.length;
    toggleAll.indeterminate = selected > 0 && selected < keys.length;
  }
  const remove = section.querySelector("[data-unassigned-delete]");
  if (remove) remove.disabled = selected === 0;
}

function addManagementRow(list) {
  const rows = Array.from(list.querySelectorAll("[data-draft-row]"));
  const names = new Set(rows.filter((row) => row.dataset.deleted !== "true")
    .map((row) => row.querySelector("form").elements.namedItem("name").value.trim().toLowerCase()));
  let number = Number(list.dataset.nextDraft || 1);
  while (names.has(`new ${number}`)) number++;
  list.dataset.nextDraft = String(number + 1);
  const row = list.querySelector("[data-new-row]").content.firstElementChild.cloneNode(true);
  const ids = new Map();
  for (const element of row.querySelectorAll("[id]")) {
    const id = element.id;
    element.id = id.startsWith("new-") ? id.replace("new-", `new-${number}-`) : `${id}-${number}`;
    ids.set(id, element.id);
  }
  // Keep labels, help popovers and HTMX targets scoped to this draft's controls.
  for (const element of row.querySelectorAll("*")) {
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
  row.querySelector("details").open = true;
  list.querySelector(".management-rows").append(row);
  htmx.process(row);
  updateManagementDrafts();
  name.focus();
  name.select();
  return row;
}

function managementDraft(list) {
  const kind = list.dataset.managementKind;
  const fields = {
    personas: ["name", "persona_text"],
    providers: ["name", "notes", "interaction_method", "url", "discovery_url", "discovery_protocol",
      "confirm_connection_change", "confirm_external", "confirm_shared"],
    models: ["provider_id", "name", "model_id", "context_window_tokens", "max_output_tokens", "reasoning_mode",
      "input_per_million", "cached_input_per_million", "output_per_million"],
  };
  const rows = [];
  for (const row of list.querySelectorAll("[data-draft-row]")) {
    const form = row.querySelector("form");
    const deleted = row.dataset.deleted === "true";
    if (!deleted && !form.checkValidity()) {
      row.querySelector("details").open = true;
      form.reportValidity();
      return null;
    }
    const data = new FormData(form);
    const values = { id: row.dataset.id, deleted };
    for (const name of fields[kind]) {
      if (name.startsWith("confirm_")) values[name] = data.has(name);
      else if (name.endsWith("_tokens")) values[name] = Number(data.get(name));
      else if (name.endsWith("_per_million")) {
        const raw = data.get(name);
        values[name] = raw === null || String(raw).trim() === "" ? null : Number(raw);
      }
      else values[name] = data.get(name) ?? "";
    }
    rows.push(values);
  }
  return { kind, baseline: list.dataset.baseline, rows };
}

document.addEventListener("click", (event) => {
  const target = event.target;
  if (!(target instanceof Element)) return;
  if (target.closest("[data-management-add]")) {
    addManagementRow(target.closest("#management-list"));
    return;
  }
  const row = target.closest("[data-draft-row]");
  if (!row) return;
  const form = row.querySelector("form");
  const details = row.querySelector("details");
  if (target.closest("[data-stage-delete]")) {
    if (!row.dataset.id) {
      const list = row.closest("#management-list");
      row.remove();
      list.querySelector("[data-management-add]").focus();
      updateManagementDrafts();
      return;
    }
    form.reset();
    details.open = false;
    details.hidden = true;
    row.dataset.deleted = "true";
    const deleted = row.querySelector("[data-deleted-row]");
    deleted.querySelector("[data-deleted-label]").textContent = row.dataset.rowName;
    deleted.hidden = false;
    deleted.querySelector("button").focus();
  } else if (target.closest("[data-undo-delete]")) {
    delete row.dataset.deleted;
    form.reset();
    row.querySelector("[data-deleted-row]").hidden = true;
    details.hidden = false;
    details.querySelector("summary").focus();
  } else if (target.closest("[data-duplicate-profile], [data-duplicate-persona]")) {
    const destination = addManagementRow(row.closest("#management-list"));
    const newForm = destination.querySelector("form");
    for (const control of form.elements) {
      const copy = control.name && newForm.elements.namedItem(control.name);
      if (copy && !["interaction_method", "url"].includes(control.name)) copy.value = control.value;
    }
    newForm.elements.namedItem("name").value += " (copy)";
    destination.querySelector("details").open = true;
    newForm.elements.namedItem("name").focus();
  }
  updateManagementDrafts();
});

document.addEventListener("submit", (event) => {
  const form = event.target;
  if (form.matches?.("[data-draft-form]")) {
    event.preventDefault();
    form.closest("#management-list").querySelector('[name="action"][value="apply"]').click();
    return;
  }
  if (form.id !== "management-save") return;
  const list = form.closest("#management-list");
  if (!managementHasChanges(list)) {
    event.preventDefault();
    dismissManagementPopover?.();
    return;
  }
  const draft = managementDraft(list);
  if (!draft) {
    event.preventDefault();
    event.stopImmediatePropagation();
    return;
  }
  form.elements.namedItem("draft").value = JSON.stringify(draft);
}, true);

let focusBeforeOutsideClick = null;
document.addEventListener("pointerdown", () => {
  focusBeforeOutsideClick = document.activeElement;
}, true);

// Manual popovers are needed because native light-dismiss cannot be cancelled.
document.addEventListener("click", (event) => {
  const popover = document.querySelector("#management-popover:popover-open, #fortress-settings:popover-open");
  if (!popover || popover.contains(event.target)) return;
  const dismiss = popover.id === "management-popover" ? dismissManagementPopover : dismissFortressSettings;
  if (dismiss && !dismiss(false)) {
    event.preventDefault();
    event.stopImmediatePropagation();
    if (popover.contains(focusBeforeOutsideClick)) focusBeforeOutsideClick.focus();
  }
}, true);

window.addEventListener("beforeunload", (event) => {
  const chatDraft = document.getElementById("message");
  const openDialogs = document.querySelectorAll("#management-popover:popover-open, #fortress-settings:popover-open");
  const dirtyDialog = Array.from(openDialogs).some((dialog) =>
    dialog.getAttribute("aria-busy") === "true" ||
    dialog.querySelector("#management-list") && managementHasChanges(dialog.querySelector("#management-list")) ||
    Array.from(dialog.querySelectorAll("form")).some((form) => formHasChanges(form, true, true)));
  if (dirtyDialog || chatDraft?.value) {
    event.preventDefault();
    event.returnValue = "";
  }
});

document.addEventListener("DOMContentLoaded", updateManagementDrafts);
document.addEventListener("input", updateManagementDrafts);
document.addEventListener("change", updateManagementDrafts);
document.addEventListener("htmx:after:swap", updateManagementDrafts);
document.addEventListener("htmx:finally:request", updateManagementDrafts);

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

const managementPopover = document.getElementById("management-popover");
if (managementPopover) {
  const content = document.getElementById("management-content");
  const status = document.getElementById("management-status");
  const personaSelector = document.getElementById("persona-selector");
  const personaStatus = document.getElementById("persona-refresh-status");
  let returnFocus = null;
  const views = {
    "/ai-configurations": "#management-list",
    "/ai-providers": "#management-list",
    "/ai-personas": "#management-list",
    "/ai-keys": "#api-keys",
  };
  let savedView = null;
  let pendingRequests = 0;

  function canDiscardManagementEdits() {
    const list = content.querySelector("#management-list");
    if (list) return !managementHasChanges(list) || window.confirm("Discard changes since the last Apply and close?");
    return !Array.from(content.querySelectorAll("form"))
      .some((form) => formHasChanges(form, true, true)) ||
      window.confirm("Discard unsaved edits and close?");
  }

  function closeManagement(restoreFocus = true) {
    if (pendingRequests) {
      status.textContent = "Wait for the current request to finish before closing.";
      return false;
    }
    if (!canDiscardManagementEdits()) return false;
    htmx.trigger(managementPopover, "htmx:abort");
    managementPopover.hidePopover();
    content.replaceChildren();
    savedView = null;
    status.textContent = "";
    if (restoreFocus) returnFocus?.focus();
    return true;
  }
  dismissManagementPopover = closeManagement;

  function openManagement(url, link) {
    if (managementPopover.matches(":popover-open")) return;
    const trigger = link?.closest(".navigation-popover")
      ? document.getElementById(activePopoverTrigger) || link
      : link || document.querySelector(".site-name");
    const menu = trigger?.closest(".navigation-menu");
    const toggle = document.getElementById("navigation-toggle");
    returnFocus = menu
      ? (getComputedStyle(toggle).display === "none" ? menu.querySelector(":scope > summary") : toggle)
      : trigger;
    managementPopover.showPopover();
    closeNavigation();
    content.replaceChildren();
    status.textContent = "Loading...";
    managementPopover.focus();
    htmx.ajax("GET", url.pathname + url.search, {
      source: managementPopover,
      target: content,
      select: views[url.pathname],
      swap: "innerHTML ignoreTitle:true",
    });
  }

  content.addEventListener("click", (event) => {
    if (event.target.closest("[data-management-cancel]")) closeManagement();
  });
  document.addEventListener("htmx:before:request", (event) => {
    const ctx = event.detail.ctx;
    if (!content.contains(ctx.sourceElement)) return;
    pendingRequests++;
    ctx.managementRequest = true;
    managementPopover.setAttribute("aria-busy", "true");
  });
  document.addEventListener("htmx:finally:request", (event) => {
    const ctx = event.detail.ctx;
    if (!ctx.managementRequest) return;
    pendingRequests--;
    if (!pendingRequests) {
      managementPopover.removeAttribute("aria-busy");
      updateManagementDrafts();
      const list = content.querySelector("#management-list");
      if (ctx.response?.status >= 200 && ctx.response.status < 300 && list?.dataset.close === "true") {
        closeManagement();
      }
    }
  });
  document.addEventListener("htmx:before:swap", (event) => {
    const target = managementRequestTarget(event.detail.ctx);
    if (!["management-list", "api-keys"].includes(target?.id) && !target?.hasAttribute("data-credential-id")) return;
    const rows = target.hasAttribute("data-credential-id") ? [target] :
      Array.from(target.querySelectorAll("[data-draft-row], [data-credential-id]"));
    savedView = {
      target,
      scroll: content.scrollTop,
      sections: Array.from(target.querySelectorAll("details[id]")).map((details) => ({
        id: details.id,
        open: details.open,
      })),
      rows: rows.map((row) => ({
        id: row.dataset.id ?? row.dataset.credentialId,
        name: row.querySelector('[name="name"]')?.value.trim(),
        open: Array.from(row.querySelectorAll("details")).map((details) => details.open),
      })),
    };
  });
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !managementPopover.matches(":popover-open") ||
        document.querySelector(":popover-open:not(#management-popover)")) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    closeManagement();
  }, true);

  document.addEventListener("click", (event) => {
    const link = event.target.closest?.("a[href]");
    if (!link || event.defaultPrevented || event.button !== 0 ||
        event.metaKey || event.ctrlKey || event.shiftKey || event.altKey ||
        link.target || link.hasAttribute("download")) return;
    const url = new URL(link.href);
    if (url.origin !== location.origin) return;
    const select = views[url.pathname];
    if (!select) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    if (link.hasAttribute("data-budget-open-models")) {
      document.getElementById("budget-dialog")?.close();
    }
    openManagement(url, link);
  }, true);

  document.addEventListener("DOMContentLoaded", () => {
    const params = new URLSearchParams(location.search);
    const initialView = params.get("manage");
    if (initialView && Object.hasOwn(views, initialView)) {
      const url = new URL(initialView, location.origin);
      history.replaceState(null, "", location.pathname + location.hash);
      openManagement(url, null);
    }
  });

  document.addEventListener("htmx:after:swap", (event) => {
    const target = managementRequestTarget(event.detail.ctx);
    if (target === content) {
      status.textContent = "";
      content.querySelector("[data-key-error], h2")?.focus();
      return;
    }
    if (["management-list", "api-keys"].includes(target?.id) || target?.id?.startsWith("credential-")) {
      const current = document.getElementById(target.id);
      if (current && savedView && current !== savedView.target) {
        for (const section of savedView.sections || []) {
          const details = document.getElementById(section.id);
          if (details) details.open = section.open;
        }
        const rows = current.hasAttribute("data-credential-id") ? [current] :
          Array.from(current.querySelectorAll("[data-draft-row], [data-credential-id]"));
        for (const row of rows) {
          const previous = savedView.rows.find((old) =>
            old.id ? old.id === (row.dataset.id ?? row.dataset.credentialId) :
              old.name && old.name === row.dataset.rowName);
          Array.from(row.querySelectorAll("details")).forEach((details, index) => {
            details.open = previous?.open[index] ?? false;
          });
        }
        content.scrollTop = savedView.scroll;
      }
      savedView = null;
      if (event.detail.ctx.response.status >= 400) {
        current?.querySelector("#management-error, [data-key-error]")?.focus();
      } else {
        (current?.querySelector('button[name="action"][value="ok"]') ||
          current?.querySelector("summary, h2") || current)?.focus();
      }
      updateManagementDrafts();
      return;
    }
    if (["management-error", "api-keys-status"].includes(target?.id)) {
      (target.querySelector("[data-key-error]") || target).focus();
      return;
    }
    if (target === personaSelector) {
      personaStatus.textContent = "";
    }
  });

  document.addEventListener("htmx:before:swap", (event) => {
    const target = managementRequestTarget(event.detail.ctx);
    if (event.detail.ctx.response.status < 400) return;
    if (event.detail.ctx.sourceElement === personaSelector && target === personaSelector) {
      event.preventDefault();
      personaStatus.textContent = "Could not refresh the chat Persona selector. Reload the page to try again.";
      return;
    }
    if (event.detail.ctx.sourceElement !== managementPopover || target !== content) return;
    const { select, text } = event.detail.ctx;
    if (select && new DOMParser().parseFromString(text || "", "text/html").querySelector(select)) return;
    event.preventDefault();
    status.textContent = "Could not load AI management. Press Escape or click outside this dialog, then try again.";
  });

  document.addEventListener("htmx:error", (event) => {
    if (event.detail.error?.name === "AbortError") return;
    if (event.detail.ctx?.sourceElement?.hasAttribute("data-model-suggestions-toggle")) return;
    if (event.detail.ctx?.sourceElement === personaSelector) {
      personaStatus.textContent = "Could not refresh the chat Persona selector. Reload the page to try again.";
    } else if (event.detail.ctx?.sourceElement === managementPopover) {
      status.textContent = "Could not load AI management. Check the connection and try again.";
    } else if (content.contains(event.detail.ctx?.sourceElement)) {
      status.textContent = "Could not confirm the change. Your drafts are still here; check the connection, then reopen the dialog to check saved settings before retrying.";
    }
  });
}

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
