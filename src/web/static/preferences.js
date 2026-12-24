document.querySelectorAll(".navigation-preference-form").forEach((form) => {
  const controls = Array.from(form.querySelectorAll("input, select"));
  const status = form.querySelector('[role="status"]');
  const kind = form.dataset.preferenceKind || form.id;
  let savedValue = form.dataset.savedValue;
  let focusedControl = null;

  function restoreSelection() {
    for (const control of controls) {
      if (control.tagName === "SELECT") {
        control.value = savedValue;
      } else {
        control.checked = control.type === "checkbox" ? savedValue === "true" : control.value === savedValue;
      }
    }
  }

  form.addEventListener("change", () => {
    focusedControl = controls.includes(document.activeElement) ? document.activeElement : null;
    status.setAttribute("role", "status");
    status.setAttribute("aria-live", "polite");
    status.textContent = "";
  }, true);

  form.addEventListener("htmx:finally:request", (event) => {
    const response = event.detail.ctx?.response;
    const confirmed = status.querySelector("[data-preference-value]")?.dataset.preferenceValue;
    const succeeded = response && response.status >= 200 && response.status < 300;
    let value;
    let valid;
    if (kind === "currency") {
      value = form.querySelector("select")?.value;
      valid = succeeded && typeof value === "string" && value.length > 0;
    } else {
      value = confirmed;
      valid = succeeded && (kind === "theme-form"
        ? confirmed === "light" || confirmed === "dark"
        : confirmed === "true" || confirmed === "false");
    }
    if (valid) {
      savedValue = value;
      form.dataset.savedValue = value;
      if (form.id === "theme-form") {
        document.documentElement.dataset.theme = value;
      }
      if (kind === "currency") {
        document.querySelectorAll("[data-currency-symbol]").forEach((element) => {
          element.textContent = value;
        });
      }
    } else {
      status.setAttribute("role", "alert");
      status.setAttribute("aria-live", "assertive");
      status.textContent = event.detail.ctx?.text ||
        "Could not confirm the setting. Your previous selection is still active; reload the page to check.";
    }
    restoreSelection();
    const previousFocus = focusedControl;
    focusedControl = null;
    queueMicrotask(() => {
      if (previousFocus?.isConnected && document.activeElement === document.body) {
        previousFocus.focus();
      }
    });
  });
});
