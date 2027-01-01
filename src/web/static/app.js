const notifications = document.getElementById("notifications");
const notificationLimit = Number(notifications.dataset.historyLimit);
const bottomTolerance = 4;
let followIncoming = false;
let notificationsAtBottom = true;
let rollbackFloor;

const notificationFilters = {
  diagnostic: document.getElementById("show-diagnostic"),
  tracing: document.getElementById("show-tracing"),
  automatic: document.getElementById("show-automatic"),
};

const filterTrigger = document.querySelector(".conversation-filter-trigger");

function updateFilterIndicator() {
  if (!filterTrigger || typeof filterTrigger.setAttribute !== "function") return;
  const active = Object.values(notificationFilters).filter((checkbox) => checkbox?.checked).length;
  filterTrigger.setAttribute(
    "aria-label",
    active > 0 ? `Filter conversation messages, ${active} active` : "Filter conversation messages"
  );
}

function updateNotifications() {
  const entries = notifications.querySelectorAll(".notification");
  for (let i = 0; i < entries.length - notificationLimit; i++) {
    entries[i].remove();
  }
}

notifications.addEventListener("htmx:sse:before:message", (event) => {
  if (!event.detail.message.event) {
    followIncoming =
      notifications.scrollHeight - notifications.clientHeight - notifications.scrollTop <= bottomTolerance;
  }
});

notifications.addEventListener("scroll", () => {
  notificationsAtBottom =
    notifications.scrollHeight - notifications.clientHeight - notifications.scrollTop <= bottomTolerance;
});

notifications.addEventListener("htmx:sse:after:message", (event) => {
  if (!event.detail.message.event) {
    updateNotifications();
    applyRollbackFloor();
    if (followIncoming) {
      notifications.scrollTop = notifications.scrollHeight;
    }
  }
});

// Hidden notification kinds are filtered by CSS from these checkboxes; the
// choices are remembered; the initial defaults come from the checkboxes.
for (const checkbox of Object.values(notificationFilters)) {
  const saved = localStorage.getItem(checkbox.id);
  checkbox.checked = saved === null ? checkbox.defaultChecked : saved === "true";
  checkbox.addEventListener("change", () => {
    localStorage.setItem(checkbox.id, checkbox.checked);
    updateNotifications();
    notifications.scrollTop = notifications.scrollHeight;
    updateFilterIndicator();
  });
}
updateFilterIndicator();

// The server sends a "beep" event only for live (not replayed) notifications.
document.addEventListener("beep", beep);

// The server sends a "reset" event when the notification log was truncated
// (for example by a rollback) and the browser's remembered ids no longer
// mean anything. The replay that follows rebuilds the log from scratch.
notifications.addEventListener("reset", (event) => {
  // Native form resets also bubble; only the stream itself can clear history.
  if (event.target !== notifications) return;
  notifications.replaceChildren();
});

// The server pushes the rollback floor whenever it changes. Any Rollback
// button for a message that has fallen below it is no longer eligible and is
// removed outright; an empty payload means nothing is eligible at all.
function applyRollbackFloor() {
  if (rollbackFloor === undefined) return;
  for (const form of notifications.querySelectorAll(".rollback-form")) {
    if (rollbackFloor === null || Number(form.dataset.id) < rollbackFloor) {
      form.remove();
    }
  }
}

document.addEventListener("rollback-floor", (event) => {
  rollbackFloor = event.detail.data === "" ? null : Number(event.detail.data);
  applyRollbackFloor();
});

function beep() {
  try {
    const context = new AudioContext();
    const oscillator = context.createOscillator();
    const gain = context.createGain();
    oscillator.frequency.value = 660;
    gain.gain.value = 0.05;
    oscillator.connect(gain).connect(context.destination);
    oscillator.start();
    oscillator.stop(context.currentTime + 0.15);
    oscillator.onended = () => context.close();
  } catch {
    // Audio may be blocked until the page has had user interaction.
  }
}

const chatDraftKey = "dfcompanion-chat-draft";
const chatDraftStatus = document.getElementById("chat-draft-status");
const chatDivider = document.getElementById("chat-divider");
const conversationSection = document.querySelector(".conversation-section");
let chatMessage = document.getElementById("message");
let editorHeight = chatMessage.getBoundingClientRect().height;
let preferredEditorHeight = editorHeight;
let editorMaxHeight = editorHeight;
let dividerDrag;

function updateDividerBounds() {
  const conversationMinHeight = parseFloat(getComputedStyle(conversationSection).minHeight);
  const available = conversationSection.clientHeight - conversationMinHeight;
  const overflow = Math.max(0, document.documentElement.scrollHeight - window.innerHeight);
  editorMaxHeight = Math.max(80, editorHeight + available - overflow);
  chatDivider.setAttribute("aria-valuemax", Math.round(editorMaxHeight));
}

function fitEditor() {
  updateDividerBounds();
  editorHeight = Math.round(Math.max(80, Math.min(editorMaxHeight, preferredEditorHeight)));
  if (chatMessage.style.height !== `${editorHeight}px`) {
    chatMessage.style.height = `${editorHeight}px`;
  }
  chatDivider.setAttribute("aria-valuenow", editorHeight);
  chatDivider.setAttribute("aria-valuetext", `${editorHeight} pixels`);
}

function resizeEditor(height) {
  updateDividerBounds();
  preferredEditorHeight = Math.max(80, Math.min(editorMaxHeight, height));
  fitEditor();
}

chatDivider.addEventListener("pointerdown", (event) => {
  if (event.button !== 0) return;
  chatDivider.setPointerCapture(event.pointerId);
  dividerDrag = { y: event.clientY, height: editorHeight };
  event.preventDefault();
});

chatDivider.addEventListener("pointermove", (event) => {
  if (dividerDrag && chatDivider.hasPointerCapture(event.pointerId)) {
    resizeEditor(dividerDrag.height + dividerDrag.y - event.clientY);
  }
});

chatDivider.addEventListener("lostpointercapture", () => {
  dividerDrag = undefined;
});

chatDivider.addEventListener("keydown", (event) => {
  updateDividerBounds();
  let height;
  switch (event.key) {
    case "ArrowUp": height = editorHeight + 16; break;
    case "ArrowDown": height = editorHeight - 16; break;
    case "Home": height = 80; break;
    case "End": height = editorMaxHeight; break;
    default: return;
  }
  event.preventDefault();
  resizeEditor(height);
});

const layoutObserver = new ResizeObserver(fitEditor);
layoutObserver.observe(conversationSection);
let commandOutput = document.getElementById("command-output");
layoutObserver.observe(commandOutput);
window.addEventListener("resize", fitEditor);
new ResizeObserver(() => {
  if (notificationsAtBottom) {
    notifications.scrollTop = notifications.scrollHeight;
  }
}).observe(notifications);
fitEditor();

function saveChatDraft() {
  try {
    if (chatMessage.value === "") {
      sessionStorage.removeItem(chatDraftKey);
    } else {
      sessionStorage.setItem(chatDraftKey, chatMessage.value);
    }
    chatDraftStatus.textContent = "";
  } catch {
    chatDraftStatus.textContent = "The chat draft could not be saved or cleared in this browser.";
  }
}

try {
  const draft = sessionStorage.getItem(chatDraftKey);
  if (draft !== null) {
    chatMessage.value = draft;
  }
} catch {
  chatDraftStatus.textContent = "The chat draft could not be restored in this browser.";
}

document.addEventListener("input", (event) => {
  if (event.target === chatMessage) {
    saveChatDraft();
  }
});

window.addEventListener("beforeunload", (event) => {
  if (!chatMessage.value) return;
  event.preventDefault();
  event.returnValue = "";
});

document.addEventListener("htmx:after:swap", () => {
  const currentOutput = document.getElementById("command-output");
  if (currentOutput !== commandOutput) {
    layoutObserver.unobserve(commandOutput);
    commandOutput = currentOutput;
    layoutObserver.observe(commandOutput);
    fitEditor();
  }
  const currentMessage = document.getElementById("message");
  if (currentMessage && currentMessage !== chatMessage) {
    chatMessage = currentMessage;
    chatMessage.style.height = `${editorHeight}px`;
    saveChatDraft();
  }
});

document.getElementById("chat-form").addEventListener("htmx:finally:request", () => {
  // HTMX reenables the original textarea after this event, including on errors.
  queueMicrotask(() => {
    if (document.getElementById("chat-focus-preference").dataset.enabled !== "true") return;
    const active = document.activeElement;
    if (active === document.body || active === chatMessage || active?.id === "chat-send") {
      document.getElementById("message").focus({ preventScroll: true });
    }
  });
});

// Sending clears the box through an out-of-band swap in the server's reply.
// Enter-to-send stays here: htmx trigger filters need eval, which the CSP forbids.
// Delegated, because a successful send replaces the textarea element.
document.addEventListener("keydown", (event) => {
  // Enter sends; Shift+Enter inserts a newline. Ignore Enter while composing (IME).
  if (
    event.target.id === "message" &&
    event.key === "Enter" &&
    !event.shiftKey &&
    !event.isComposing
  ) {
    event.preventDefault();
    if (event.target.value.trim() !== "" && !document.getElementById("chat-send").disabled) {
      document.getElementById("chat-form").requestSubmit();
    }
  }
});

document.getElementById("copy-dfhack-command").addEventListener("click", async () => {
  const command = document.getElementById("dfhack-command").textContent;
  const status = document.getElementById("copy-status");
  try {
    await navigator.clipboard.writeText(command);
    status.textContent = "Copied.";
  } catch (error) {
    status.textContent = `Could not copy command: ${error.message}`;
  }
});

const budgetDialog = document.getElementById("budget-dialog");
const budgetWarningDialog = document.getElementById("budget-warning-dialog");

function updateBudgetDialogActions() {
  const form = document.getElementById("budget-dialog-form");
  if (!form) return;
  const continueButton = form.querySelector("[data-budget-continue]");
  if (!continueButton) return;
  const spendingLimit = form.elements.namedItem("spending_limit");
  const limitChanged = spendingLimit && spendingLimit.value !== form.dataset.savedSpendingLimit;
  // The expenditure field is read-only now: Continue becomes available when the
  // limit was raised or when the saved expenditure was just reset to zero.
  const resetDone = form.dataset.budgetResetDone === "true";
  continueButton.disabled = !spendingLimit || (!limitChanged && !resetDone);
}

function showBudgetDialogContent(html) {
  const content = document.getElementById("budget-dialog-content");
  if (!budgetDialog || !content) return;
  if (!html) {
    if (budgetDialog.open) budgetDialog.close();
    content.replaceChildren();
    return;
  }
  content.innerHTML = html;
  htmx.process(content);
  updateBudgetDialogActions();
  if (!budgetDialog.open) budgetDialog.showModal();
  content.querySelector("#budget-dialog-title")?.focus();
}

document.addEventListener("budget-dialog", (event) => {
  showBudgetDialogContent(event.detail?.data || "");
});

document.addEventListener("budget-dialog-close", () => {
  if (budgetDialog?.open) budgetDialog.close();
});

const installDialog = document.getElementById("install-dialog");

function installDialogContent() {
  return document.getElementById("install-dialog-content");
}

// The confirmation checkbox only appears when files would be replaced, and
// choosing to replace them has to be deliberate.
function updateInstallDialogActions() {
  const form = document.getElementById("install-dialog-form");
  if (!form) return;
  const confirm = form.querySelector("[data-install-confirm]");
  const submit = form.querySelector('button[type="submit"]');
  if (!submit) return;
  submit.disabled = Boolean(confirm) && !confirm.checked;
}

function focusInstallDialogContent() {
  const content = installDialogContent();
  const focusTarget =
    content?.querySelector('[role="alert"]') ||
    content?.querySelector('[role="status"]') ||
    content?.querySelector("#install-dialog-title");
  focusTarget?.focus();
}

// The details panel lives inside the prompt's content, so a content swap would
// destroy it while it is still open, leaving a modal overlay over nothing.
function closeInstallDetails() {
  const details = document.getElementById("install-dialog-details");
  if (details?.open) details.close();
}

function showInstallDialogContent(html) {
  const content = installDialogContent();
  if (!installDialog || !content) return;
  closeInstallDetails();
  // An empty payload means there is nothing to say, so the dialog goes away.
  if (!html) {
    if (installDialog.open) installDialog.close();
    content.replaceChildren();
    return;
  }
  content.innerHTML = html;
  htmx.process(content);
  updateInstallDialogActions();
  // The server marks whether this update should bring the dialog forward.
  // A background update only refreshes the contents, and Settings >
  // "Check mod health..." brings them up on request. Once an installation
  // becomes current without a prompt, close the dialog on success.
  const body = content.querySelector(".install-dialog-body");
  if (body?.dataset.installOpen === "true") {
    if (!installDialog.open) installDialog.showModal();
  } else if (body?.dataset.installState === "current" && installDialog.open) {
    installDialog.close();
  }
  // A modal dialog has to hold focus, and the swap has just replaced whatever
  // element held it - including the details panel. Letting focus fall to the
  // page behind would take the keyboard out of the dialog.
  if (installDialog.open) focusInstallDialogContent();
}

document.addEventListener("install-dialog", (event) => {
  showInstallDialogContent(event.detail?.data || "");
});

// Esc closes the dialog natively. Record the dismissal the same way as the
// close button, so the dialog is not brought forward again for this connection.
installDialog?.addEventListener("cancel", (event) => {
  // A nested dialog's cancel bubbles up to here, which would look like the
  // user dismissed the whole prompt. Only the prompt's own Esc counts.
  if (event.target !== installDialog) return;
  document.querySelector("#install-dialog-content [data-install-dialog-close]")?.click();
});

document.addEventListener("budget-warning", (event) => {
  const content = document.getElementById("budget-warning-content");
  if (!budgetWarningDialog || !content || !event.detail?.data) return;
  content.innerHTML = event.detail.data;
  htmx.process(content);
  if (!budgetWarningDialog.open) budgetWarningDialog.showModal();
  content.querySelector("#budget-warning-title")?.focus();
});

document.addEventListener("click", (event) => {
  if (event.target.closest?.("[data-budget-dialog-close]")) {
    budgetDialog?.close();
  }
  if (event.target.closest?.("[data-budget-warning-close]")) {
    budgetWarningDialog?.close();
  }
  if (event.target.closest?.("[data-install-dialog-close]")) {
    if (installDialog?.open) installDialog.close();
  }
  if (event.target.closest?.("[data-install-details-open]")) {
    const details = document.getElementById("install-dialog-details");
    if (details && !details.open) {
      details.showModal();
      details.querySelector("#install-dialog-details-title")?.focus();
    }
  }
  if (event.target.closest?.("[data-install-details-close]")) {
    // Closing a modal dialog returns focus to the control that opened it, which
    // is the "Details..." button this panel was opened from.
    closeInstallDetails();
  }
});

document.addEventListener("input", (event) => {
  if (event.target.closest?.("#budget-dialog-form")) updateBudgetDialogActions();
});

document.addEventListener("change", (event) => {
  if (event.target.closest?.("#budget-dialog-form")) updateBudgetDialogActions();
  if (event.target.closest?.("#install-dialog-form")) updateInstallDialogActions();
});

document.addEventListener("DOMContentLoaded", () => {
  updateBudgetDialogActions();
  updateInstallDialogActions();
  if (budgetDialog?.dataset.open === "true" && !budgetDialog.open) {
    budgetDialog.showModal();
    budgetDialog.querySelector("#budget-dialog-title")?.focus();
  }
  if (installDialog?.dataset.open === "true" && !installDialog.open) {
    installDialog.showModal();
    focusInstallDialogContent();
  }
});

document.addEventListener("htmx:after:swap", (event) => {
  const source = event.detail?.ctx?.sourceElement;
  if (source?.hasAttribute?.("data-budget-reset")) {
    // The Reset request swapped the safeguard card in place; record the new
    // expenditure baseline so Continue can be offered without a limit edit.
    const dialogForm = document.getElementById("budget-dialog-form");
    if (dialogForm) {
      const expenditure = dialogForm.elements.namedItem("expenditure");
      const saved = dialogForm.elements.namedItem("saved_expenditure");
      if (expenditure) dialogForm.dataset.savedExpenditure = expenditure.value;
      if (expenditure && saved) saved.value = expenditure.value;
      dialogForm.dataset.budgetResetDone = "true";
    }
    updateBudgetDialogActions();
  }
  const rawTarget = event.detail?.ctx?.target;
  const target = typeof rawTarget === "string" ? document.querySelector(rawTarget) : rawTarget;
  const targetId = target?.id || event.target?.id;
  if (targetId === "budget-dialog-content") {
    updateBudgetDialogActions();
    const content = document.getElementById("budget-dialog-content");
    (content?.querySelector('[role="alert"]') ||
      content?.querySelector('[role="status"]') ||
      content?.querySelector("#budget-dialog-title"))?.focus();
  }
  if (targetId === "install-dialog-content") {
    updateInstallDialogActions();
    focusInstallDialogContent();
  }
});

// The server records the outcome as a Status message in the conversation pane,
// so this request must not also write one here. The element only reports
// failures, which the server cannot observe.
document.getElementById("copy-conversation").addEventListener("click", async () => {
  const status = document.getElementById("copy-conversation-status");
  status.textContent = "";
  try {
    const filters = new URLSearchParams({
      diagnostic: notificationFilters.diagnostic.checked,
      tracing: notificationFilters.tracing.checked,
      automatic: notificationFilters.automatic.checked,
    });
    const response = await fetch(`/conversation.md?${filters}`);
    if (!response.ok) {
      throw new Error(`Request failed with status ${response.status}`);
    }
    const transcript = await response.text();
    if (transcript.length > 0) {
      await navigator.clipboard.writeText(transcript);
    }
  } catch (error) {
    status.textContent = `Could not copy conversation: ${error.message}`;
  }
});
