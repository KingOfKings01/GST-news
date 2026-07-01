const { invoke } = window.__TAURI__.core;

let statusBadge;
let lastRunDateText;
let emailCheckbox;
let autostartCheckbox;
let recipientEmailInput;
let runBtn;
let btnText;
let btnSpinner;
let promptTemplateInput;
let savePromptBtn;

async function updateUI() {
  try {
    const statusData = await invoke("get_status");
    
    // Update status badge class & text
    statusBadge.textContent = statusData.status;
    statusBadge.className = "badge"; // Reset classes
    
    const statusLower = statusData.status.toLowerCase();
    if (statusLower.includes("idle")) {
      statusBadge.classList.add("badge-idle");
      setBtnLoading(false);
    } else if (statusLower.includes("running")) {
      statusBadge.classList.add("badge-running");
      setBtnLoading(true);
    } else if (statusLower.includes("success")) {
      statusBadge.classList.add("badge-success");
      setBtnLoading(false);
    } else if (statusLower.includes("error")) {
      statusBadge.classList.add("badge-error");
      setBtnLoading(false);
    } else if (statusLower.includes("skipped")) {
      statusBadge.classList.add("badge-skipped");
      setBtnLoading(false);
    } else {
      statusBadge.classList.add("badge-idle");
      setBtnLoading(false);
    }

    // Update last run date
    lastRunDateText.textContent = statusData.last_run_date || "Never";

    // Sync switch states (only if we're not running to prevent snapping toggles)
    if (!statusLower.includes("running")) {
      emailCheckbox.checked = statusData.email_enabled;
      autostartCheckbox.checked = statusData.auto_start;
      if (document.activeElement !== recipientEmailInput) {
        recipientEmailInput.value = statusData.recipient_email;
      }
    }

    // Load template only if not currently focused by the user (prevents interrupting user typing)
    if (document.activeElement !== promptTemplateInput) {
      promptTemplateInput.value = statusData.prompt_template;
    }
  } catch (error) {
    console.error("Failed to query status:", error);
  }
}

function setBtnLoading(loading) {
  if (loading) {
    runBtn.disabled = true;
    btnText.textContent = "Running automation...";
    btnSpinner.classList.remove("hidden");
  } else {
    runBtn.disabled = false;
    btnText.textContent = "Run Scraping Now";
    btnSpinner.classList.add("hidden");
  }
}

async function saveSettings() {
  try {
    await invoke("update_config", {
      emailEnabled: emailCheckbox.checked,
      autoStart: autostartCheckbox.checked,
      promptTemplate: promptTemplateInput.value,
      recipientEmail: recipientEmailInput.value
    });
  } catch (error) {
    console.error("Failed to save settings:", error);
  }
}

async function triggerScrape() {
  try {
    setBtnLoading(true);
    statusBadge.textContent = "Starting...";
    statusBadge.className = "badge badge-running";
    await invoke("trigger_scrape");
  } catch (error) {
    statusBadge.textContent = "Failed to start";
    statusBadge.className = "badge badge-error";
    setBtnLoading(false);
    console.error("Failed to trigger scrape:", error);
  }
}

window.addEventListener("DOMContentLoaded", () => {
  statusBadge = document.getElementById("status-badge");
  lastRunDateText = document.getElementById("last-run-date");
  emailCheckbox = document.getElementById("email-enabled-checkbox");
  autostartCheckbox = document.getElementById("autostart-checkbox");
  recipientEmailInput = document.getElementById("recipient-email-input");
  runBtn = document.getElementById("run-btn");
  btnText = document.getElementById("btn-text");
  btnSpinner = document.getElementById("btn-spinner");
  promptTemplateInput = document.getElementById("prompt-template-input");
  savePromptBtn = document.getElementById("save-prompt-btn");

  // Load initial settings and status
  updateUI();

  // Periodically poll for status updates (every 2 seconds)
  setInterval(updateUI, 2000);

  // Wire up configuration changes
  emailCheckbox.addEventListener("change", saveSettings);
  autostartCheckbox.addEventListener("change", saveSettings);
  recipientEmailInput.addEventListener("change", saveSettings);
  savePromptBtn.addEventListener("click", async () => {
    savePromptBtn.disabled = true;
    const originalText = savePromptBtn.textContent;
    savePromptBtn.textContent = "Saving...";
    await saveSettings();
    savePromptBtn.textContent = "Saved!";
    setTimeout(() => {
      savePromptBtn.textContent = originalText;
      savePromptBtn.disabled = false;
    }, 1500);
  });

  // Wire up manual trigger
  runBtn.addEventListener("click", triggerScrape);
});
