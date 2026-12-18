const navigation = document.querySelector(".site-navigation");
const lifecycle = document.getElementById("lifecycle-state");
const fortressStatus = document.getElementById("navigation-fortress-state");
if (lifecycle && fortressStatus) {
  const updateFortressStatus = () => {
    fortressStatus.textContent = lifecycle.textContent.replace(/\s+/g, " ").trim();
  };
  new MutationObserver(updateFortressStatus).observe(lifecycle, { childList: true, subtree: true, characterData: true });
  updateFortressStatus();
}

function closeNavigation() {
  const active = document.querySelector(".navigation-submenu-trigger[data-popover-active]");
  const popover = active && document.getElementById(active.getAttribute("popovertarget"));
  if (popover?.matches(":popover-open")) popover.hidePopover();
  navigation.querySelectorAll(".navigation-menu[open]").forEach((menu) => {
    menu.open = false;
  });
  document.getElementById("navigation-toggle").checked = false;
}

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
  if (link && location.pathname === "/ai-accounts" && link.pathname === "/ai-accounts") {
    const id = new URL(link.href).searchParams.get("open");
    const row = id && document.getElementById(`account-${id}`);
    const disclosure = row?.querySelector(".row-disclosure");
    if (disclosure) {
      event.preventDefault();
      closeNavigation();
      row.scrollIntoView({ block: "nearest" });
      if (row.classList.contains("model-expanded-row")) {
        disclosure.focus();
      } else {
        disclosure.click();
      }
      return;
    }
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
  document.getElementById(triggerId)?.focus();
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
  if (!["active-configuration", "persona-selector", "automatic-turns"].includes(id)) return;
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
  (control?.querySelector("summary") || target.querySelector("button"))?.focus();
}

if (location.pathname === "/" && location.hash) {
  openChatTarget(location.hash);
}

window.addEventListener("hashchange", () => {
  if (location.pathname === "/" && location.hash) openChatTarget(location.hash);
});
