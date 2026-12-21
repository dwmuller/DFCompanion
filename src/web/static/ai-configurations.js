let providersPromise = null;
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

function managementHasChanges(list) {
  return Array.from(list.querySelectorAll("[data-draft-row]")).some((row) =>
    row.dataset.deleted === "true" || formHasChanges(row.querySelector("form"), false, true));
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
    for (const attribute of ["for", "popovertarget", "aria-describedby", "aria-labelledby", "hx-target"]) {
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
  form.dataset.previousProviderName = name.value;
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
    accounts: ["name", "interaction_method", "url", "discovery_url", "discovery_protocol",
      "confirm_connection_change", "confirm_external", "confirm_shared"],
    models: ["account_id", "name", "model_id", "context_window_tokens", "max_output_tokens", "reasoning_mode"],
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
  } else if (target.closest("[data-duplicate-profile]")) {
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

function updateEditors() {
  updateManagementDrafts();
  document.querySelectorAll("[data-editor]").forEach((editor) => {
    const form = editor.querySelector("[data-editor-form]");
    const save = editor.querySelector("[data-editor-save]");
    if (form && save) save.disabled = !formHasChanges(form);
    const keyForm = editor.querySelector("form[data-editor-extra] input[type=password]");
    const keySave = editor.querySelector("[data-key-save]");
    if (keyForm && keySave) keySave.disabled = keyForm.value.length === 0;
  });
}

document.addEventListener("DOMContentLoaded", updateEditors);
document.addEventListener("input", updateEditors);
document.addEventListener("change", updateEditors);
document.addEventListener("htmx:after:swap", updateEditors);
document.addEventListener("htmx:finally:request", updateEditors);

document.addEventListener("click", (event) => {
  const target = event.target;
  if (!(target instanceof Element)) return;
  const close = target.closest("[data-editor-close]");
  const summary = target.closest("summary");
  const editor = (close || summary)?.closest("[data-editor]");
  const summaryClose = summary && editor instanceof HTMLDetailsElement &&
    summary.parentElement === editor && editor.open;
  if (!editor || (!close && !summaryClose)) return;
  const forms = editor.querySelectorAll("[data-editor-form], [data-editor-extra]");
  if (Array.from(forms).some((form) => formHasChanges(form, true)) &&
      !window.confirm("Discard unsaved edits and close?")) {
    event.preventDefault();
    event.stopImmediatePropagation();
    return;
  }
  if (editor instanceof HTMLDetailsElement) {
    forms.forEach((form) => form.reset());
    if (close) {
      editor.open = false;
      editor.querySelector("summary")?.focus();
    }
    updateEditors();
  }
}, true);

document.addEventListener("submit", (event) => {
  const form = event.target;
  const editor = form.closest?.("tr.model-profile-row[data-editor]");
  if (form.matches?.("[data-editor-form]") && editor &&
      Array.from(editor.querySelectorAll("[data-editor-extra]")).some((extra) => formHasChanges(extra, true)) &&
      !window.confirm("Save this profile and discard the unsaved duplicate?")) {
    event.preventDefault();
    event.stopImmediatePropagation();
  }
}, true);

document.addEventListener("htmx:after:swap", (event) => {
  const target = event.target;
  if (document.body.classList.contains("accounts-page") ||
      target instanceof Element && target.closest(".account-table")) {
    if (target instanceof Element && target.matches("tr.account-row")) {
      target.querySelector("button")?.focus();
    } else if (target instanceof Element && target.id === "account-empty") {
      target.previousElementSibling?.querySelector("button")?.focus();
    } else if (target instanceof Element && target.matches(".account-section")) {
      target.querySelector("summary, button")?.focus();
    }
    return;
  }
  if (!document.body.classList.contains("models-page") &&
      !(target instanceof Element && target.closest("#configuration-list"))) {
    return;
  }
  const row = event.target;
  if (!(row instanceof Element) || !row.matches("tr.model-profile-row, tr.model-create-row")) {
    return;
  }
  row.querySelector(".row-disclosure, .model-form [name=account_id], .model-form [name=name], button")?.focus();
});

const managementPopover = document.getElementById("management-popover");
if (managementPopover) {
  const content = document.getElementById("management-content");
  const closeButton = document.getElementById("management-close");
  const status = document.getElementById("management-status");
  const personaSelector = document.getElementById("persona-selector");
  const personaStatus = document.getElementById("persona-refresh-status");
  let returnFocus = null;
  let pendingAccount = null;
  const views = {
    "/ai-configurations": "#management-list",
    "/ai-accounts": "#management-list",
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
    htmx.trigger(closeButton, "htmx:abort");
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
    link?.closest(".navigation-popover")?.hidePopover();
    closeNavigation();
    pendingAccount = url.pathname === "/ai-accounts" ? url.searchParams.get("open") : null;
    content.replaceChildren();
    status.textContent = "Loading...";
    closeButton.focus();
    htmx.ajax("GET", url.pathname + url.search, {
      source: closeButton,
      target: content,
      select: views[url.pathname],
      swap: "innerHTML ignoreTitle:true",
    });
  }

  closeButton.addEventListener("click", () => closeManagement());
  content.addEventListener("click", (event) => {
    if (event.target.closest("[data-management-cancel]")) closeManagement();
  });
  document.addEventListener("htmx:before:request", (event) => {
    const ctx = event.detail.ctx;
    if (!content.contains(ctx.sourceElement)) return;
    pendingRequests++;
    ctx.managementRequest = true;
    managementPopover.setAttribute("aria-busy", "true");
    closeButton.disabled = true;
  });
  document.addEventListener("htmx:finally:request", (event) => {
    const ctx = event.detail.ctx;
    if (!ctx.managementRequest) return;
    pendingRequests--;
    if (!pendingRequests) {
      managementPopover.removeAttribute("aria-busy");
      closeButton.disabled = false;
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
      scroll: managementPopover.scrollTop,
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
    openManagement(url, link);
  }, true);

  document.addEventListener("DOMContentLoaded", () => {
    const params = new URLSearchParams(location.search);
    const initialView = params.get("manage");
    if (initialView && Object.hasOwn(views, initialView)) {
      const url = new URL(initialView, location.origin);
      if (params.has("open")) url.searchParams.set("open", params.get("open"));
      history.replaceState(null, "", location.pathname + location.hash);
      openManagement(url, null);
    }
  });

  document.addEventListener("htmx:after:swap", (event) => {
    const target = managementRequestTarget(event.detail.ctx);
    if (target === content) {
      status.textContent = "";
      closeButton.textContent = content.querySelector("#api-keys") ? "Close" : "Cancel";
      content.querySelector("[data-key-error], h2")?.focus();
      if (pendingAccount) {
        const row = document.getElementById(`account-${pendingAccount}`);
        const disclosure = row?.querySelector(".row-disclosure");
        disclosure?.scrollIntoView({ block: "nearest" });
        disclosure?.focus();
        pendingAccount = null;
      }
      return;
    }
    if (["management-list", "api-keys"].includes(target?.id) || target?.id?.startsWith("credential-")) {
      const current = document.getElementById(target.id);
      if (current && savedView && current !== savedView.target) {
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
        managementPopover.scrollTop = savedView.scroll;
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
      return;
    }
    if (target?.id !== "personas-page" || event.detail.ctx.response.status >= 400 ||
        !managementPopover.contains(content.querySelector("#personas-page"))) return;
    if (event.detail.ctx.sourceElement?.matches('form[action="/ai-personas"]')) {
      content.querySelector("#new-persona summary")?.focus();
    }
    htmx.ajax("GET", "/fragments/persona-selector", {
      source: personaSelector,
      target: personaSelector,
      swap: "innerHTML",
    });
  });

  document.addEventListener("htmx:before:swap", (event) => {
    const target = managementRequestTarget(event.detail.ctx);
    if (event.detail.ctx.response.status < 400) return;
    if (event.detail.ctx.sourceElement === personaSelector && target === personaSelector) {
      event.preventDefault();
      personaStatus.textContent = "Could not refresh the chat Persona selector. Reload the page to try again.";
      return;
    }
    if (event.detail.ctx.sourceElement !== closeButton || target !== content) return;
    const { select, text } = event.detail.ctx;
    if (select && new DOMParser().parseFromString(text || "", "text/html").querySelector(select)) return;
    event.preventDefault();
    status.textContent = "Could not load AI management. Close and try again.";
  });

  document.addEventListener("htmx:error", (event) => {
    if (event.detail.error?.name === "AbortError") return;
    if (event.detail.ctx?.sourceElement === personaSelector) {
      personaStatus.textContent = "Could not refresh the chat Persona selector. Reload the page to try again.";
    } else if (event.detail.ctx?.sourceElement === closeButton) {
      status.textContent = "Could not load AI management. Check the connection and try again.";
    } else if (content.contains(event.detail.ctx?.sourceElement)) {
      status.textContent = "Could not confirm the change. Your drafts are still here; check the connection, then reopen the dialog to check saved settings before retrying.";
    }
  });
}

function loadProviders() {
  providersPromise ??= fetch("/api/ai-providers", { cache: "no-store" }).then(
    (response) => {
      if (!response.ok) {
        throw new Error(response.statusText);
      }
      return response.json();
    },
  );
  return providersPromise;
}

function field(form, selector) {
  return form.querySelector(selector);
}

function setModelSuggestions(form, models) {
  const select = field(form, "[data-configuration-models]");
  const modelInput = field(form, "[data-configuration-model]");
  if (!select || !modelInput) {
    return;
  }
  const placeholder = document.createElement("option");
  placeholder.value = "";
  placeholder.textContent = "Choose a suggested model";
  select.replaceChildren(
    placeholder,
    ...models.map((model) => {
      const option = document.createElement("option");
      option.value = model;
      option.textContent = model;
      return option;
    }),
  );
  select.value = modelInput.value;
}

function applyProvider(form, provider) {
  const nameInput = field(form, "[name=name]");
  if (!nameInput.value || nameInput.value === form.dataset.previousProviderName) {
    nameInput.value = provider.name;
  }
  form.dataset.previousProviderName = provider.name;
  field(form, "[data-configuration-method]").value = provider.adapter_kind;
  field(form, "[name=url]").value = provider.api_url;
  setModelSuggestions(form, provider.models);
}

document.addEventListener("change", async (event) => {
  const target = event.target;
  const form = target.closest?.("[data-configuration-form]");
  if (!form) {
    return;
  }
  if (target.matches("[name=account_id]")) {
    setModelSuggestions(form, []);
    const option = target.selectedOptions[0];
    if (!option?.value) {
      return;
    }
    try {
      const providers = await loadProviders();
      if (target.value !== option.value) {
        return;
      }
      setModelSuggestions(form, providers
        .filter((provider) => provider.adapter_kind === option.dataset.method && provider.api_url === option.dataset.url)
        .flatMap((provider) => provider.models));
    } catch {
      const status = field(form, "[id$='-model-discovery-status']");
      status.textContent = "Could not load built-in model suggestions. Enter a model ID manually.";
    }
    return;
  }
  if (target.matches("[data-configuration-models]")) {
    const modelInput = field(form, "[data-configuration-model]");
    if (target.value) {
      modelInput.value = target.value;
      updateEditors();
    }
    return;
  }
  if (
    !target.matches(
      "[data-configuration-provider], [data-configuration-method]",
    )
  ) {
    return;
  }

  let providers;
  try {
    providers = await loadProviders();
  } catch {
    const status = field(form, '[role="alert"], [role="status"]');
    status.textContent = "Could not load built-in provider presets. Enter the connection details manually.";
    return;
  }

  if (target.matches("[data-configuration-provider]")) {
    if (target.value === "custom") {
      delete form.dataset.previousProviderName;
      return;
    }
    const provider = providers.find((item) => item.name === target.value);
    if (provider) {
      applyProvider(form, provider);
      updateEditors();
    }
  } else if (target.matches("[data-configuration-method]")) {
    setModelSuggestions(
      form,
      providers
        .filter((provider) => provider.adapter_kind === target.value)
        .flatMap((provider) => provider.models),
    );
  }
});

document.addEventListener("input", (event) => {
  const target = event.target;
  const form = target.closest?.("[data-configuration-form]");
  if (!form || !target.matches("[data-configuration-model]")) {
    return;
  }
  field(form, "[data-configuration-models]").value = target.value;
});
