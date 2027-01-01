const navigation = document.querySelector(".site-navigation");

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
  // Missing prices are fixed in Settings, so the dialog has done its job.
  if (opener.dataset.openSettings === "models") document.getElementById("budget-dialog")?.close();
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
