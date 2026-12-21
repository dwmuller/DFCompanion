document.querySelectorAll(".navigation-preference-form").forEach((form) => {
  const inputs = Array.from(form.querySelectorAll("input"));
  const status = form.querySelector('[role="status"]');
  let savedValue = form.dataset.savedValue;
  let focusedInput = null;

  function restoreSelection() {
    for (const input of inputs) {
      input.checked = input.type === "checkbox" ? savedValue === "true" : input.value === savedValue;
    }
  }

  form.addEventListener("change", () => {
    focusedInput = inputs.includes(document.activeElement) ? document.activeElement : null;
    status.setAttribute("role", "status");
    status.setAttribute("aria-live", "polite");
    status.textContent = "";
  }, true);

  form.addEventListener("htmx:finally:request", (event) => {
    const response = event.detail.ctx?.response;
    const confirmed = status.querySelector("[data-preference-value]")?.dataset.preferenceValue;
    const valid = form.id === "theme-form"
      ? confirmed === "light" || confirmed === "dark"
      : confirmed === "true" || confirmed === "false";
    if (response && response.status >= 200 && response.status < 300 && valid) {
      savedValue = confirmed;
      form.dataset.savedValue = confirmed;
      if (form.id === "theme-form") {
        document.documentElement.dataset.theme = confirmed;
      }
    } else {
      status.setAttribute("role", "alert");
      status.setAttribute("aria-live", "assertive");
      status.textContent = event.detail.ctx?.text ||
        "Could not confirm the setting. Your previous selection is still active; reload the page to check.";
    }
    restoreSelection();
    const previousFocus = focusedInput;
    focusedInput = null;
    queueMicrotask(() => {
      if (previousFocus?.isConnected && document.activeElement === document.body) {
        previousFocus.focus();
      }
    });
  });
});
