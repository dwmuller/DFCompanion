let providersPromise = null;
let dismissManagementPopover;
let dismissFortressSettings;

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
    if (control instanceof HTMLInputElement && ["checkbox", "radio"].includes(control.type)) {
      control.defaultChecked = control.checked;
    } else if (control instanceof HTMLSelectElement) {
      const selected = control.value;
      for (const option of control.options) option.defaultSelected = option.value === selected;
      control.value = selected;
    } else if (control instanceof HTMLTextAreaElement ||
        control instanceof HTMLInputElement && !["hidden", "submit", "button"].includes(control.type)) {
      control.defaultValue = control.value;
    }
  }
}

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
    Array.from(dialog.querySelectorAll("form")).some((form) => formHasChanges(form, true, true)));
  if (dirtyDialog || chatDraft?.value) {
    event.preventDefault();
    event.returnValue = "";
  }
});

function updateEditors() {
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
    "/ai-configurations": "main > header, main > section.models-list",
    "/ai-accounts": "main > header, main > section.models-list",
    "/ai-personas": "#personas-page",
  };

  function canDiscardManagementEdits() {
    return !Array.from(content.querySelectorAll("form"))
      .some((form) => formHasChanges(form, true, true)) ||
      window.confirm("Discard unsaved edits and close?");
  }

  function closeManagement(restoreFocus = true) {
    if (!canDiscardManagementEdits()) return false;
    htmx.trigger(closeButton, "htmx:abort");
    managementPopover.hidePopover();
    content.replaceChildren();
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
    const target = event.detail.ctx.target;
    if (target === content) {
      status.textContent = "";
      if (pendingAccount) {
        const row = document.getElementById(`account-${pendingAccount}`);
        const disclosure = row?.querySelector(".row-disclosure");
        disclosure?.scrollIntoView({ block: "nearest" });
        disclosure?.focus();
        pendingAccount = null;
      }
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
    const target = event.detail.ctx.target;
    if (event.detail.ctx.response.status < 400) return;
    if (event.detail.ctx.sourceElement === personaSelector && target === personaSelector) {
      event.preventDefault();
      personaStatus.textContent = "Could not refresh the chat Persona selector. Reload the page to try again.";
      return;
    }
    if (event.detail.ctx.sourceElement !== closeButton || target !== content) return;
    event.preventDefault();
    status.textContent = "Could not load AI management. Close and try again.";
  });

  document.addEventListener("htmx:error", (event) => {
    if (event.detail.error?.name === "AbortError") return;
    if (event.detail.ctx?.sourceElement === personaSelector) {
      personaStatus.textContent = "Could not refresh the chat Persona selector. Reload the page to try again.";
    } else if (event.detail.ctx?.sourceElement === closeButton) {
      status.textContent = "Could not load AI management. Check the connection and try again.";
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
    return;
  }

  if (target.matches("[data-configuration-provider]")) {
    if (target.value === "custom") {
      const nameInput = field(form, "[name=name]");
      if (nameInput.value === form.dataset.previousProviderName) {
        nameInput.value = "";
      }
      delete form.dataset.previousProviderName;
      return;
    }
    const provider = providers.find((item) => item.name === target.value);
    if (provider) {
      applyProvider(form, provider);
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
