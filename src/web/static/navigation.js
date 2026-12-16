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
  navigation.querySelectorAll(".navigation-menu[open]").forEach((menu) => {
    menu.open = false;
  });
  document.getElementById("navigation-toggle").checked = false;
}

document.addEventListener("click", (event) => {
  if (!navigation.contains(event.target)) {
    closeNavigation();
    return;
  }
  const link = event.target.closest("a");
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

function openChatTarget(hash) {
  const id = hash.slice(1);
  if (!["active-configuration", "persona-selector", "automatic-turns", "notification-filters"].includes(id)) return;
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
