const navigation = document.querySelector(".site-navigation");
const lifecycle = document.getElementById("lifecycle-state");
const fortressSettings = document.getElementById("fortress-settings");
const fortressTrigger = document.getElementById("fortress-settings-trigger");
const globalSettings = document.getElementById("global-settings-popover");
const globalSettingsTrigger = document.getElementById("global-settings-trigger");
let dismissGlobalSettings;
let fortressSession = "";
let openedFortressSession = "";
let fortressSaving = false;
let fortressSaveAction = "";
function focusSettingsMenu() {
  const toggle = document.getElementById("navigation-toggle");
  const target = getComputedStyle(toggle).display === "none"
    ? navigation.querySelector("#settings-menu > summary") : toggle;
  target?.focus();
}
if (lifecycle && fortressSettings && fortressTrigger) {
  const checkinControl = document.getElementById("checkin-control");
  const closeFortressPopovers = () => {
    document.getElementById("navigation-persona-popover")?.hidePopover();
    fortressSettings.querySelectorAll(":popover-open").forEach((popover) => popover.hidePopover());
  };
  const updateFortressButtons = () => {
    const form = document.getElementById("fortress-settings-form");
    const unavailable = !form || !document.getElementById("fortress-persona") ||
      fortressSaving || fortressSession !== openedFortressSession;
    document.getElementById("fortress-settings-apply").disabled =
      unavailable || !formHasChanges(form, true, true);
    document.getElementById("fortress-settings-ok").disabled = unavailable;
  };
  const updateFortressStatus = () => {
    const indicator = lifecycle.querySelector(".lifecycle-indicator");
    fortressSession = indicator?.dataset.fortressSession || "";
    const settingsSession = checkinControl.querySelector('input[name="session_id"]')?.value || "";
    fortressTrigger.disabled = fortressSaving || !fortressSession || settingsSession !== fortressSession;
    if (fortressSettings.matches(":popover-open") && fortressSession !== openedFortressSession) {
      const form = document.getElementById("fortress-settings-form");
      if (form && (fortressSaving || formHasChanges(form, true, true))) {
        const error = document.getElementById("fortress-settings-error");
        error.dataset.sessionChanged = "true";
        error.textContent = "Fortress changed. These edits cannot be saved here; cancel and reopen settings." +
          (error.dataset.saveError ? ` ${error.dataset.saveError}` : "");
        document.getElementById("fortress-settings-apply").disabled = true;
        document.getElementById("fortress-settings-ok").disabled = true;
      } else {
        fortressSettings.hidePopover();
        closeFortressPopovers();
        document.getElementById("chat-status").textContent = "Fortress changed; reopen Fortress settings.";
        focusSettingsMenu();
      }
    } else {
      const error = document.getElementById("fortress-settings-error");
      if (error?.dataset.sessionChanged) {
        delete error.dataset.sessionChanged;
        error.textContent = error.dataset.saveError || "";
        updateFortressButtons();
      }
    }
  };
  new MutationObserver(updateFortressStatus).observe(lifecycle, { childList: true, subtree: true, characterData: true });
  new MutationObserver(updateFortressStatus).observe(checkinControl, { childList: true, subtree: true });
  updateFortressStatus();
  fortressTrigger.addEventListener("click", () => {
    openedFortressSession = fortressSession;
    document.getElementById("fortress-settings-content").textContent = "Loading fortress settings...";
    document.getElementById("fortress-settings-apply").disabled = true;
    document.getElementById("fortress-settings-ok").disabled = true;
    document.getElementById("fortress-settings-name").textContent =
      lifecycle.querySelector(".lifecycle-detail")?.textContent || "Current fortress";
    closeNavigation();
    fortressSettings.showPopover();
    document.getElementById("fortress-settings-heading").focus();
  });
  const closeFortressSettings = (restoreFocus = true) => {
    if (fortressSaving) return false;
    const form = document.getElementById("fortress-settings-form");
    if (form && formHasChanges(form, true, true) &&
        !confirm("Discard unsaved edits and close?")) return false;
    htmx.trigger(fortressTrigger, "htmx:abort");
    fortressSettings.hidePopover();
    closeFortressPopovers();
    if (restoreFocus) focusSettingsMenu();
    return true;
  };
  dismissFortressSettings = closeFortressSettings;
  fortressSettings.addEventListener("click", (event) => {
    if (event.target.id === "fortress-settings-cancel") closeFortressSettings();
  });
  fortressSettings.addEventListener("change", (event) => {
    if (event.target.closest("#fortress-settings-form")) {
      document.getElementById("fortress-settings-status").textContent = "";
      updateFortressButtons();
    }
  });
  fortressSettings.addEventListener("submit", (event) => {
    if (event.target.id !== "fortress-settings-form") return;
    const persona = document.getElementById("fortress-persona");
    if (persona.value !== persona.dataset.original &&
        !confirm("Changing the Persona may prevent reuse of cached prompt context, increasing the cost of subsequent requests. Continue?")) {
      event.preventDefault();
      event.stopImmediatePropagation();
      return;
    }
    fortressSaveAction = event.submitter?.value || "ok";
  }, true);
  document.addEventListener("htmx:after:swap", (event) => {
    if (event.detail.ctx.target.id === "fortress-settings-content" &&
        fortressSettings.matches(":popover-open")) {
      const persona = document.getElementById("fortress-persona");
      updateFortressButtons();
      if (fortressSession !== openedFortressSession) updateFortressStatus();
      persona?.focus();
    }
  });
  document.addEventListener("htmx:before:request", (event) => {
    if (event.target.id !== "fortress-settings-form") return;
    fortressSaving = true;
    fortressSettings.setAttribute("aria-busy", "true");
    updateFortressStatus();
    event.target.querySelectorAll("button, select, input:not([type=hidden])").forEach((control) => { control.disabled = true; });
    fortressSettings.querySelectorAll(".fortress-settings-actions button").forEach((button) => { button.disabled = true; });
    const error = document.getElementById("fortress-settings-error");
    delete error.dataset.saveError;
    error.textContent = "";
    document.getElementById("fortress-settings-status").textContent = "Saving...";
  });
  document.addEventListener("htmx:finally:request", (event) => {
    if (event.target.id !== "fortress-settings-form") return;
    fortressSaving = false;
    fortressSettings.removeAttribute("aria-busy");
    updateFortressStatus();
    event.target.querySelectorAll("button, select, input:not([type=hidden])").forEach((control) => { control.disabled = false; });
    document.getElementById("fortress-settings-cancel").disabled = false;
    updateFortressButtons();
    const response = event.detail.ctx.response;
    const error = event.target.querySelector("#fortress-settings-error");
    const status = event.target.querySelector("#fortress-settings-status");
    const sessionChanged = fortressSession !== openedFortressSession;
    if (!response || response.status < 200 || response.status >= 300) {
      status.textContent = "";
      const message = event.detail.ctx.text ||
        "Could not confirm the save. Reopen settings to check.";
      error.dataset.saveError = message;
      error.textContent = sessionChanged
        ? `Fortress changed. These edits cannot be saved here; cancel and reopen settings. ${message}`
        : message;
      if (!fortressSettings.matches(":popover-open")) {
        document.getElementById("chat-status").textContent = error.textContent;
      }
      return;
    }
    const persona = event.target.querySelector("#fortress-persona");
    persona.dataset.original = persona.value;
    markFormSaved(event.target);
    delete error.dataset.saveError;
    status.textContent = "";
    updateFortressButtons();
    if (sessionChanged) error.textContent = "Fortress changed; cancel and reopen Fortress settings.";
    if (fortressSaveAction === "ok" && fortressSettings.matches(":popover-open")) closeFortressSettings();
  });
  document.addEventListener("htmx:error", (event) => {
    if (event.target.id === "fortress-settings-form") {
      event.target.querySelector("#fortress-settings-error").textContent =
        "Could not confirm the save. Reopen settings to check.";
    }
  });
  document.addEventListener("htmx:error", (event) => {
    if (event.detail.error?.name === "AbortError") return;
    const source = event.detail.ctx?.sourceElement || event.target;
    if (source !== fortressTrigger) return;
    const loading = document.getElementById("fortress-settings-content");
    if (loading?.textContent?.includes("Loading fortress settings")) {
      loading.textContent = "Fortress settings could not be loaded. Close and try again.";
    }
  });
}

if (globalSettings && globalSettingsTrigger) {
  const content = document.getElementById("global-settings-content");
  const heading = document.getElementById("global-settings-heading");
  const applyButton = document.getElementById("global-settings-apply");
  const okButton = document.getElementById("global-settings-ok");
  let saving = false;
  let saveAction = "";
  let openedFromStatusBar = false;

  const form = () => document.getElementById("global-settings-form");
  const hasChanges = () => {
    const current = form();
    if (!current) return false;
    const saved = {
      currency_symbol: current.dataset.savedCurrency,
      persona_id: current.dataset.savedPersona,
      model_id: current.dataset.savedModel,
      budget_enforcement_enabled: current.dataset.savedBudgetEnabled,
      pause_game_on_budget_violation: current.dataset.savedPauseGame,
      spending_limit: current.dataset.savedSpendingLimit,
      expenditure: current.dataset.savedExpenditure,
    };
    return Array.from(current.querySelectorAll("select, input:not([type=hidden])")).some((control) => {
      if (saved[control.name] === undefined) return false;
      if (control.type === "checkbox") return String(control.checked) !== saved[control.name];
      return control.value !== saved[control.name];
    });
  };
  const updateButtons = () => {
    const current = form();
    applyButton.disabled = saving || !current || !hasChanges();
    okButton.disabled = saving || !current;
  };
  const closeGlobalSettings = (restoreFocus = true) => {
    if (saving) return false;
    if (globalSettings.matches(":popover-open") && hasChanges() &&
        !confirm("Discard changes since the last Apply and close?")) return false;
    htmx.trigger(globalSettingsTrigger, "htmx:abort");
    globalSettings.hidePopover();
    content.replaceChildren();
    if (restoreFocus) {
      if (openedFromStatusBar) document.querySelector("[data-open-global-settings]")?.focus();
      else focusSettingsMenu();
    }
    return true;
  };
  dismissGlobalSettings = closeGlobalSettings;

  document.addEventListener("click", (event) => {
    if (!event.target.closest?.("[data-open-global-settings]")) return;
    globalSettingsTrigger.click();
    openedFromStatusBar = true;
  });
  globalSettingsTrigger.addEventListener("click", () => {
    openedFromStatusBar = false;
    content.textContent = "Loading global settings...";
    applyButton.disabled = true;
    okButton.disabled = true;
    globalSettings.removeAttribute("aria-busy");
    closeNavigation();
    globalSettings.showPopover();
    heading.focus();
  });
  globalSettings.addEventListener("click", (event) => {
    if (event.target.id === "global-settings-cancel") closeGlobalSettings();
  });
  globalSettings.addEventListener("change", (event) => {
    const current = event.target.closest?.("#global-settings-form");
    if (!current) return;
    const error = current.querySelector("#global-settings-error");
    if (error) error.textContent = "";
    updateButtons();
  });
  globalSettings.addEventListener("submit", (event) => {
    if (event.target.id !== "global-settings-form") return;
    saveAction = event.submitter?.value || "ok";
  }, true);
  document.addEventListener("htmx:before:request", (event) => {
    if (event.target.id !== "global-settings-form") return;
    saving = true;
    globalSettings.setAttribute("aria-busy", "true");
    updateButtons();
    event.target.querySelectorAll("select, input:not([type=hidden])").forEach((control) => { control.disabled = true; });
    const error = event.target.querySelector("#global-settings-error");
    if (error) error.textContent = "";
  });
  document.addEventListener("htmx:after:swap", (event) => {
    const ctx = event.detail.ctx;
    const target = typeof ctx.target === "string"
      ? (ctx.target === "this" ? ctx.sourceElement : document.querySelector(ctx.target))
      : ctx.target;
    const loaded = target === content || target?.id === "global-settings-content";
    const saved = target?.id === "global-settings-form" || ctx.sourceElement?.id === "global-settings-form";
    if (!loaded && !saved) return;
    if (!globalSettings.matches(":popover-open") || saving) return;
    updateButtons();
  });
  document.addEventListener("htmx:finally:request", (event) => {
    if (event.detail.ctx.sourceElement?.id !== "global-settings-form" &&
        event.target.id !== "global-settings-form") return;
    saving = false;
    globalSettings.removeAttribute("aria-busy");
    const currentForm = form();
    currentForm?.querySelectorAll("select, input:not([type=hidden])").forEach((control) => { control.disabled = false; });
    updateButtons();
    const response = event.detail.ctx.response;
    if (!response) {
      saveAction = "";
      const error = currentForm?.querySelector("#global-settings-error");
      if (error) {
        error.textContent = "Could not confirm the save. Reopen Global settings to check.";
        error.focus();
      }
      return;
    }
    if (response.status < 200 || response.status >= 300) {
      saveAction = "";
      currentForm?.querySelector("#global-settings-error")?.focus();
      return;
    }
    if (saveAction === "ok" && globalSettings.matches(":popover-open")) {
      saveAction = "";
      closeGlobalSettings();
      return;
    }
    saveAction = "";
    queueMicrotask(() => {
      if (document.activeElement === document.body && !okButton.disabled) okButton.focus();
    });
  });
  document.addEventListener("htmx:error", (event) => {
    const source = event.detail.ctx?.sourceElement || event.target;
    if (source !== globalSettingsTrigger) return;
    content.textContent = "Could not load global settings. Try again.";
    applyButton.disabled = true;
    okButton.disabled = true;
  });
  let focusBeforeOutsideClick = null;
  document.addEventListener("pointerdown", (event) => {
    if (globalSettings.matches(":popover-open") && !globalSettings.contains(event.target)) {
      focusBeforeOutsideClick = document.activeElement;
    }
  }, true);
  document.addEventListener("click", (event) => {
    if (!globalSettings.matches(":popover-open") || globalSettings.contains(event.target)) return;
    if (!closeGlobalSettings(false)) {
      event.preventDefault();
      event.stopImmediatePropagation();
      if (globalSettings.contains(focusBeforeOutsideClick)) focusBeforeOutsideClick.focus();
    }
  }, true);
  window.addEventListener("beforeunload", (event) => {
    if (globalSettings.matches(":popover-open") && (saving || hasChanges())) {
      event.preventDefault();
      event.returnValue = "";
    }
  });
}

// Opens the Settings window, or brings the one already open to the front.
function openSettingsWindow(section) {
  const url = section ? `/settings#${section}` : "/settings";
  // The native window handles every new-window request and keeps one copy.
  if (window.ipc) {
    window.open(url, "_blank");
    return;
  }
  // In a browser, a named tab is reused without reloading it and losing edits.
  const target = window.open("", "dfc-settings");
  if (!target) return;
  if (target.location.pathname !== "/settings") target.location.href = url;
  else if (section) target.location.hash = section;
  target.focus();
}
document.addEventListener("click", (event) => {
  const opener = event.target.closest?.("[data-open-settings]");
  if (!opener) return;
  closeNavigation();
  openSettingsWindow(opener.dataset.openSettings);
});

function closeNavigation() {
  document.querySelectorAll(".navigation-popover:popover-open").forEach((popover) => {
    popover.hidePopover();
  });
  navigation.querySelectorAll(".navigation-menu[open]").forEach((menu) => {
    menu.open = false;
  });
  document.getElementById("navigation-toggle").checked = false;
}

// Help dialogs open from the Help menu but live outside it. The trigger is
// hidden when the menu closes, so return focus to the Help summary if the
// dialog closes without the player having moved focus elsewhere.
document.querySelectorAll(".navigation-dialog-trigger").forEach((trigger) => {
  trigger.addEventListener("click", () => {
    const dialog = document.getElementById(trigger.getAttribute("popovertarget"));
    if (dialog) {
      dialog.menuOwner = trigger.closest(".navigation-menu")?.querySelector(":scope > summary") || null;
      dialog.trigger = trigger;
    }
    closeNavigation();
  });
});
document.querySelectorAll(".help-dialog").forEach((dialog) => {
  dialog.addEventListener("toggle", () => {
    if (dialog.matches(":popover-open")) return;
    const owner = dialog.menuOwner;
    const trigger = dialog.trigger;
    dialog.menuOwner = null;
    dialog.trigger = null;
    const active = document.activeElement;
    if (owner && (!active || active === document.body || active === trigger || dialog.contains(active))) {
      owner.focus();
    }
  });
});

let activePopoverTrigger = "";
document.addEventListener("click", (event) => {
  const trigger = event.target.closest("[popovertarget^='navigation-']");
  if (!trigger) return;
  const popover = document.getElementById(trigger.getAttribute("popovertarget"));
  if (popover.matches(":popover-open") && activePopoverTrigger !== trigger.id) {
    popover.hidePopover();
  }
  activePopoverTrigger = trigger.id;
  const content = popover.querySelector(".navigation-submenu-content");
  const loading = document.createElement("p");
  loading.textContent = "Loading...";
  content.replaceChildren(loading);
}, true);

document.addEventListener("click", (event) => {
  if (!navigation.contains(event.target) && !event.target.closest(".navigation-popover")) {
    closeNavigation();
    return;
  }
  const link = event.target.closest("a");
  if (link?.classList.contains("navigation-external-link")) {
    closeNavigation();
    return;
  }
  if (!link || link.pathname !== "/" || !link.hash || location.pathname !== "/") {
    return;
  }
  event.preventDefault();
  history.replaceState(null, "", link.hash);
  closeNavigation();
  openChatTarget(link.hash);
});

document.addEventListener("keydown", (event) => {
  if (event.key !== "Escape") return;
  if (globalSettings?.matches(":popover-open") && !document.querySelector(":popover-open:not(#global-settings-popover)")) {
    event.preventDefault();
    dismissGlobalSettings?.();
    return;
  }
  if (fortressSettings?.matches(":popover-open") && !document.querySelector(":popover-open:not(#fortress-settings)")) {
    event.preventDefault();
    const cancel = document.getElementById("fortress-settings-cancel");
    if (cancel) cancel.click();
    else if (!fortressSaving) {
      fortressSettings.hidePopover();
      focusSettingsMenu();
    }
    return;
  }
  const filters = document.getElementById("notification-filters");
  if (filters?.matches(":popover-open")) {
    event.preventDefault();
    filters.hidePopover();
    document.querySelector('[popovertarget="notification-filters"]').focus();
    return;
  }
  const popover = document.querySelector(".navigation-popover:popover-open");
  if (popover) {
    event.preventDefault();
    popover.hidePopover();
    document.getElementById(activePopoverTrigger)?.focus();
    return;
  }
  if (document.querySelector(":popover-open")) return;
  const menu = navigation.querySelector(".navigation-menu[open]");
  if (menu) {
    event.preventDefault();
    closeNavigation();
    const toggle = document.getElementById("navigation-toggle");
    if (getComputedStyle(toggle).display === "none") {
      menu.querySelector("summary").focus();
    } else {
      toggle.focus();
    }
  }
});

let restoringChoiceFocus = "";
document.addEventListener("htmx:before:request", (event) => {
  if (event.target.matches?.(".navigation-submenu-content form")) {
    restoringChoiceFocus = activePopoverTrigger;
  }
});
document.addEventListener("htmx:after:swap", (event) => {
  if (!restoringChoiceFocus || !event.target.matches?.(".navigation-submenu-content")) return;
  const triggerId = restoringChoiceFocus;
  restoringChoiceFocus = "";
  if (event.detail.ctx.response.status >= 400) {
    const error = event.target.querySelector('[role="alert"]');
    if (error) {
      error.tabIndex = -1;
      error.focus();
    }
    return;
  }
  const popover = event.target.closest(".navigation-popover");
  if (popover.matches(":popover-open")) popover.hidePopover();
  closeNavigation();
  const trigger = document.getElementById(triggerId);
  const menu = trigger?.closest(".navigation-menu");
  const toggle = document.getElementById("navigation-toggle");
  const focusTarget = menu
    ? (getComputedStyle(toggle).display === "none" ? menu.querySelector(":scope > summary") : toggle)
    : trigger;
  focusTarget?.focus();
});

document.addEventListener("htmx:error", (event) => {
  const source = event.target;
  const targetId = source.getAttribute?.("popovertarget");
  const popover = source.closest?.(".navigation-popover") || (targetId && document.getElementById(targetId));
  if (!popover?.matches(".navigation-popover")) return;
  console.error("Navigation request failed", event.detail.error);
  const content = popover.querySelector(".navigation-submenu-content");
  let message = content.querySelector("[data-navigation-error]");
  if (!message) {
    message = document.createElement("p");
    message.dataset.navigationError = "";
    message.setAttribute("role", "alert");
    content.append(message);
  }
  message.textContent = "Could not load or update this menu. Try again.";
  restoringChoiceFocus = "";
});

function openChatTarget(hash) {
  const id = hash.slice(1);
  if (!["active-configuration", "persona-selector"].includes(id)) return;
  const target = document.getElementById(id);
  if (!target) return;
  if (navigation.contains(target)) {
    document.getElementById("navigation-toggle").checked = true;
  }
  let details = target.closest("details");
  while (details) {
    details.open = true;
    details = details.parentElement.closest("details");
  }
  const control = target.matches("details") ? target : target.querySelector("details");
  if (control) control.open = true;
  target.scrollIntoView({ block: "nearest" });
  (control?.querySelector("summary") || target.querySelector("input:not([type=hidden]), button"))?.focus();
}

if (location.pathname === "/" && location.hash) {
  openChatTarget(location.hash);
}

window.addEventListener("hashchange", () => {
  if (location.pathname === "/" && location.hash) openChatTarget(location.hash);
});
