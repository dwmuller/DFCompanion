const notifications = document.getElementById("notifications");
const notificationLimit = Number(notifications.dataset.historyLimit);
const bottomTolerance = 4;
let followIncoming = false;

const notificationFilters = {
  "game-event": document.getElementById("show-game-events"),
  status: document.getElementById("show-status"),
  diagnostic: document.getElementById("show-diagnostic"),
  tracing: document.getElementById("show-tracing"),
};

function updateNotifications() {
  const entries = notifications.querySelectorAll(".notification");
  for (let i = 0; i < entries.length - notificationLimit; i++) {
    entries[i].remove();
  }
  let previousKind = null;
  for (const entry of notifications.querySelectorAll(".notification")) {
    const kind = entry.dataset.kind;
    if (notificationFilters[kind] && !notificationFilters[kind].checked) {
      continue;
    }
    entry.querySelector(".notification-header").classList.toggle("repeated", kind === previousKind);
    previousKind = kind;
  }
}

notifications.addEventListener("htmx:sse:before:message", (event) => {
  if (!event.detail.message.event) {
    followIncoming =
      notifications.scrollHeight - notifications.clientHeight - notifications.scrollTop <= bottomTolerance;
  }
});

notifications.addEventListener("htmx:sse:after:message", (event) => {
  if (!event.detail.message.event) {
    updateNotifications();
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
  });
}

// The server sends a "beep" event only for live (not replayed) notifications.
document.addEventListener("beep", beep);

// The server sends a "reset" event when the notification log was truncated
// (for example by a rollback) and the browser's remembered ids no longer
// mean anything. The replay that follows rebuilds the log from scratch.
document.addEventListener("reset", () => {
  notifications.replaceChildren();
});

// The server pushes the rollback floor whenever it changes. Any Rollback
// button for a message that has fallen below it is no longer eligible and is
// removed outright; an empty payload means nothing is eligible at all.
document.addEventListener("rollback-floor", (event) => {
  const floor = event.detail.data === "" ? null : Number(event.detail.data);
  for (const form of notifications.querySelectorAll(".rollback-form")) {
    if (floor === null || Number(form.dataset.id) < floor) {
      form.remove();
    }
  }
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

// Automatic turns cost tokens, so they are opt-in. The browser remembers the
// choices; the form's hx-trigger="load" then tells the service on each page load.
for (const id of ["event-turns", "periodic-turns"]) {
  const checkbox = document.getElementById(id);
  checkbox.checked = localStorage.getItem(id) === "true";
  checkbox.addEventListener("change", () => localStorage.setItem(id, checkbox.checked));
}

const chatDraftKey = "dfcompanion-chat-draft";
const chatDraftStatus = document.getElementById("chat-draft-status");
let chatMessage = document.getElementById("message");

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

document.addEventListener("htmx:after:swap", () => {
  const currentMessage = document.getElementById("message");
  if (currentMessage && currentMessage !== chatMessage) {
    chatMessage = currentMessage;
    saveChatDraft();
  }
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

document.getElementById("copy-conversation").addEventListener("click", async () => {
  const status = document.getElementById("copy-conversation-status");
  try {
    const filters = new URLSearchParams({
      game_events: notificationFilters["game-event"].checked,
      status: notificationFilters.status.checked,
      diagnostic: notificationFilters.diagnostic.checked,
      tracing: notificationFilters.tracing.checked,
    });
    const response = await fetch(`/conversation.md?${filters}`);
    if (!response.ok) {
      throw new Error(`Request failed with status ${response.status}`);
    }
    const transcript = await response.text();
    if (transcript.length === 0) {
      status.textContent = "There is no conversation to copy.";
      return;
    }
    await navigator.clipboard.writeText(transcript);
    status.textContent = "Conversation copied as Markdown.";
  } catch (error) {
    status.textContent = `Could not copy conversation: ${error.message}`;
  }
});
