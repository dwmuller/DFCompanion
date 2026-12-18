let providersPromise = null;

function formHasChanges(form, includeConfirmations = false) {
  return Array.from(form.elements).some((control) => {
    if (!control.name || control.disabled ||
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
  if (document.body.classList.contains("accounts-page")) {
    const target = event.target;
    if (target instanceof Element && target.matches("tr.account-row")) {
      target.querySelector("button")?.focus();
    } else if (target instanceof Element && target.matches(".account-section")) {
      target.querySelector("summary, button")?.focus();
    }
    return;
  }
  if (!document.body.classList.contains("models-page")) {
    return;
  }
  const row = event.target;
  if (!(row instanceof Element) || !row.matches("tr.model-profile-row, tr.model-create-row")) {
    return;
  }
  row.querySelector(".model-form [name=account_id], .model-form [name=name], .model-row-actions button, button")?.focus();
});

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
