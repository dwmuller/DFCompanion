const navigation = document.querySelector(".site-navigation");
const lifecycle = document.getElementById("lifecycle-state");
const fortressSettings = document.getElementById("fortress-settings");
const fortressTrigger = document.getElementById("fortress-settings-trigger");
let fortressSession = "";
let openedFortressSession = "";
let fortressSaving = false;
let fortressSaveAction = "";
function focusSettingsMenu() {
  const toggle = document.getElementById("navigation-toggle");
  const target = getComputedStyle(toggle).display === "none"
    ? navigation.querySelector(".navigation-menu > summary") : toggle;
  target?.focus();
}
if (lifecycle && fortressSettings && fortressTrigger) {
  const checkinControl = document.getElementById("checkin-control");
  const closeFortressPopovers = () => {
    document.getElementById("navigation-persona-popover")?.hidePopover();
    fortressSettings.querySelectorAll(":popover-open").forEach((popover) => popover.hidePopover());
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
        document.getElementById("fortress-settings-apply").disabled = fortressSaving;
        document.getElementById("fortress-settings-ok").disabled = fortressSaving;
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
      const disabled = !persona || fortressSession !== openedFortressSession;
      document.getElementById("fortress-settings-apply").disabled = disabled;
      document.getElementById("fortress-settings-ok").disabled = disabled;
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
    fortressSettings.querySelectorAll(".fortress-settings-actions button").forEach((button) => { button.disabled = false; });
    const response = event.detail.ctx.response;
    const error = event.target.querySelector("#fortress-settings-error");
    const status = event.target.querySelector("#fortress-settings-status");
    const sessionChanged = fortressSession !== openedFortressSession;
    if (sessionChanged) {
      document.getElementById("fortress-settings-apply").disabled = true;
      document.getElementById("fortress-settings-ok").disabled = true;
    }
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
    status.textContent = "Saved.";
    if (sessionChanged) error.textContent = "Fortress changed; cancel and reopen Fortress settings.";
    if (fortressSaveAction === "ok" && fortressSettings.matches(":popover-open")) closeFortressSettings();
  });
  document.addEventListener("htmx:error", (event) => {
    if (event.target.id === "fortress-settings-form") {
      event.target.querySelector("#fortress-settings-error").textContent =
        "Could not confirm the save. Reopen settings to check.";
    }
  });
}

function closeNavigation() {
  const active = navigation.querySelector(".navigation-submenu-trigger[data-popover-active]");
  const popover = active && document.getElementById(active.getAttribute("popovertarget"));
  if (popover?.matches(":popover-open")) popover.hidePopover();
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

navigation.addEventListener("toggle", (event) => {
  const menu = event.target;
  if (menu.matches?.(".navigation-menu") && !menu.open) {
    const active = menu.querySelector(".navigation-submenu-trigger[data-popover-active]");
    const popover = active && document.getElementById(active.getAttribute("popovertarget"));
    if (popover?.matches(":popover-open")) popover.hidePopover();
  }
}, true);

let activePopoverTrigger = "";
document.addEventListener("click", (event) => {
  const trigger = event.target.closest("[popovertarget^='navigation-']");
  if (!trigger) return;
  const popover = document.getElementById(trigger.getAttribute("popovertarget"));
  if (popover.matches(":popover-open") && activePopoverTrigger !== trigger.id) {
    popover.hidePopover();
  }
  document.querySelectorAll(".navigation-submenu-trigger[data-popover-active]").forEach((button) => {
    button.removeAttribute("data-popover-active");
  });
  activePopoverTrigger = trigger.id;
  if (trigger.classList.contains("navigation-submenu-trigger")) {
    trigger.setAttribute("data-popover-active", "");
  }
  const content = popover.querySelector(".navigation-submenu-content");
  const loading = document.createElement("p");
  loading.textContent = "Loading...";
  content.replaceChildren(loading);
}, true);

document.querySelectorAll(".navigation-popover").forEach((popover) => {
  popover.addEventListener("toggle", () => {
    if (popover.matches(":popover-open")) return;
    document.querySelectorAll(`.navigation-submenu-trigger[popovertarget="${popover.id}"]`).forEach((button) => {
      button.removeAttribute("data-popover-active");
    });
  });
});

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
