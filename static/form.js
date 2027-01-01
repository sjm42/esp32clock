// form.js for esp32clock

const TOKEN_KEY = "esp32clock-token";
const PAGES = {"/": "overview", "/settings": "settings", "/manage": "manage"};
/** Stands for a password that the clock has and the page has not. */
const STAND_IN = "••••••••";
const AREAS = /^(Africa|America|Antarctica|Arctic|Asia|Atlantic|Australia|Europe|Indian|Pacific)\//;
const el = (id) => document.getElementById(id);
const forms = document.forms;
const timeFormat = new Intl.DateTimeFormat(undefined, {timeZone: "UTC", hour: "2-digit", minute: "2-digit", second: "2-digit"});
const dateFormat = new Intl.DateTimeFormat(undefined, {timeZone: "UTC", dateStyle: "full"});
let token = sessionStorage.getItem(TOKEN_KEY) ?? "";
let status;
let statusAt;
let settingsLoaded = false;
let loadingSettings;
let noticeTimer;
/** Set when saved settings wait for a restart: the uptime then, and when to stop waiting. */
let restarting;
/** The broker that the saved MQTT password is for. */
let savedBroker = "";

class ApiError extends Error {
    constructor(status, message) {
        super(message);
        this.status = status;
    }
}

async function api(path, {credential = token, ...options} = {}) {
    const headers = {...options.headers};
    if (credential) headers.Authorization = `Bearer ${credential}`;
    const response = await fetch(`/api/v1/${path}`, {cache: "no-store", ...options, headers});
    const reply = await response.json().catch(() => ({}));
    if (!response.ok) throw new ApiError(response.status, reply.error || `Request failed (${response.status})`);
    return reply;
}

const send = (path, value, method = "POST") => api(path, {
    method, headers: {"Content-Type": "application/json"}, body: JSON.stringify(value),
});

/** For messages that belong to no form. */
function notify(message) {
    el("notice").textContent = message;
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => { el("notice").textContent = ""; }, 7000);
}

function setStatus(form, kind, message) {
    let status = form.querySelector(".form-status");
    if (!status) {
        status = document.createElement("div");
        status.setAttribute("role", "status");
        form.append(status);
    }
    status.className = `form-status is-${kind}`;
    status.textContent = message;
}

/** Runs `action` when the form is submitted. It returns the message to show, or nothing if the user cancelled. */
function onSubmit(name, busy, action) {
    const form = forms[name];
    form.addEventListener("submit", async (event) => {
        event.preventDefault();
        const button = form.querySelector("button[type='submit']");
        button.disabled = true;
        setStatus(form, "busy", busy);
        try {
            setStatus(form, "ok", await action(form) ?? "Cancelled");
        } catch (error) {
            setStatus(form, "error", error.message);
            if (error.status === 401) {
                lockSession();
                await refreshStatus();
                el("token").focus();
            }
        } finally {
            button.disabled = false;
        }
    });
}

function setToken(value) {
    token = value;
    if (token) sessionStorage.setItem(TOKEN_KEY, token);
    else sessionStorage.removeItem(TOKEN_KEY);
}

function setEye(input, open) {
    input.type = open ? "text" : "password";
    const button = input.nextElementSibling;
    button.setAttribute("aria-pressed", open);
    button.title = open ? "Hide" : "Show";
}

/** Shows dots for a secret that is saved. It is fetched only when the eye is pressed, as the connection is not encrypted. */
function showStored(input, saved) {
    input.value = saved ? STAND_IN : "";
    // Until it is edited, the field is not sent.
    input.dataset.stored = saved ? "yes" : "";
    input.dataset.saved = saved ? "yes" : "";
    setEye(input, false);
}

async function pressEye(input) {
    const open = input.type === "password";
    if (open && input.dataset.stored && input.value === STAND_IN) {
        const secrets = await api("settings/secrets");
        // Unless something was typed, or the page locked, meanwhile.
        if (input.value !== STAND_IN) return;
        input.value = secrets[input.name];
    }
    // Back to dots, so that what is typed next does not end up after a password out of sight.
    if (!open && input.dataset.stored) showStored(input, true);
    else setEye(input, open);
}

function addEyes() {
    for (const input of document.querySelectorAll("[data-secret]")) {
        const box = document.createElement("span");
        box.className = "secret";
        input.before(box);
        box.append(input, el("eye").content.cloneNode(true));
        box.querySelector("button").addEventListener("click", () => pressEye(input).catch((error) => notify(error.message)));
        // The first key replaces the dots as a whole.
        input.addEventListener("beforeinput", () => {
            if (input.dataset.stored && input.value === STAND_IN) input.value = "";
            input.dataset.stored = "";
        });
        input.addEventListener("input", () => { input.dataset.stored = ""; });
        // An empty field keeps the saved secret, so it shows that there is one. An optional secret is erased instead.
        input.addEventListener("blur", () => {
            if (input.dataset.saved && !input.value && !("optional" in input.dataset)) showStored(input, true);
        });
    }
}

const brokerHost = (url) => url.trim().replace(/^.*?:\/\//, "").replace(/[/?#].*$/, "").replace(/^.*@/, "").replace(/:\d*$/, "").toLowerCase();

/** The clock never sends the password of one broker to another, so it is not shown for another either. */
function followBroker() {
    const input = el("mqtt_password");
    const moved = brokerHost(el("mqtt_url").value) !== brokerHost(savedBroker);
    if (moved && input.dataset.stored) {
        showStored(input, false);
        input.dataset.moved = "yes";
    } else if (!moved && input.dataset.moved) {
        input.dataset.moved = "";
        if (!input.value) showStored(input, true);
    }
}

function showVerify() {
    el("verify-off").hidden = el("mqtt_verify").checked || !/^(mqtts|wss):/i.test(el("mqtt_url").value.trim());
}

function clearSettings() {
    settingsLoaded = false;
    forms.settings.reset();
    for (const input of forms.settings.querySelectorAll("[data-secret]")) showStored(input, false);
    forms.settings.querySelector("fieldset").disabled = true;
}

function lockSession() {
    setToken("");
    restarting = null;
    if (status) status.admin = !status.admin_token_set;
    clearSettings();
    forms.login.querySelector(".form-status")?.remove();
    showAccess();
}

function showAccess() {
    const admin = Boolean(status?.admin);
    const protectedClock = Boolean(status?.admin_token_set);
    el("login").hidden = !protectedClock || admin;
    el("lock").hidden = !protectedClock || !admin;
    el("open-warning").hidden = !status || protectedClock;
    el("token-remove-row").hidden = !protectedClock;
    el("access").hidden = !status;
    el("access").textContent = protectedClock ? (admin ? "Admin" : "Locked") : "No admin token set";
    el("access").dataset.state = !protectedClock ? "warn" : admin ? "on" : "off";
    for (const element of document.querySelectorAll("[data-admin]")) element.hidden = !admin;
    showPage();
}

/** Shows the page at the address. Without access to it that is the overview, and the page follows once unlocked. */
function showPage() {
    const page = status?.admin ? PAGES[location.pathname] ?? "overview" : "overview";
    for (const section of document.querySelectorAll("main > .page")) section.hidden = section.id !== page;
    for (const link of document.querySelectorAll(".tabs a")) {
        if (PAGES[link.pathname] === page) link.setAttribute("aria-current", "page");
        else link.removeAttribute("aria-current");
    }
}

function loadCurrentPage() {
    showPage();
    if (settingsLoaded && location.hash === "#admin_token") el("admin_token").focus();
    loadSettingsIfVisible();
}

function loadSettingsIfVisible() {
    if (location.pathname === "/settings" && status?.admin && !status.updating && !settingsLoaded && !loadingSettings) {
        loadingSettings = loadSettings().finally(() => { loadingSettings = null; });
    }
}

function duration(seconds) {
    const days = Math.floor(seconds / 86400);
    const time = [seconds / 3600 % 24, seconds / 60 % 60].map((n) => String(Math.floor(n)).padStart(2, "0")).join(":");
    return days ? `${days} d ${time}` : time;
}

function showFacts(id, rows) {
    el(id).replaceChildren(...Object.entries(rows).flatMap(([name, value]) => {
        const [term, text] = [document.createElement("dt"), document.createElement("dd")];
        term.textContent = name;
        text.textContent = value;
        return [term, text];
    }));
}

function showClock() {
    if (!status || status.utc_offset_s == null) {
        el("clock-time").textContent = "—";
        el("clock-date").textContent = "Waiting for time sync";
        return;
    }
    const elapsed = Math.floor((performance.now() - statusAt) / 1000);
    const local = new Date((status.utc + status.utc_offset_s + elapsed) * 1000);
    el("clock-time").textContent = timeFormat.format(local);
    el("clock-date").textContent = dateFormat.format(local);
}

function showTemperature(value, enabled) {
    const reading = el("outdoor-temperature");
    reading.textContent = value == null ? "—" : `${value.toFixed(1).replace("-", "−")} °C`;
    reading.classList.toggle("cold", value < 0);
    el("outdoor-status").textContent = enabled ? (value == null ? "Waiting for a reading" : "From MQTT") : "Disabled";
}

function showStatus(next) {
    // A new admin token works only after the restart, so until then the clock may refuse this page.
    if (restarting && (next.uptime_s < restarting.uptime || Date.now() > restarting.until)) restarting = null;
    if (restarting) next.admin = true;
    if (status?.admin && !next.admin) clearSettings();
    status = next;
    statusAt = performance.now();
    if (token && !status.admin) {
        setToken("");
        notify("The admin token was not accepted");
    }
    const mode = el("mode");
    mode.textContent = status.updating ? "Updating" : status.setup ? "Setup network" : status.network_up ? "Online" : "Offline";
    mode.dataset.state = status.updating || status.setup ? "warn" : status.network_up ? "on" : "bad";
    el("device").textContent = `${status.device} · v${status.firmware}`;
    document.title = `${status.device} · esp32clock`;
    el("reset-device").textContent = status.device;
    showClock();
    showTemperature(status.outdoor_temperature_c, status.mqtt_enabled);
    const kb = (bytes) => `${Math.round(bytes / 1024)} KiB`;
    showFacts("status", {
        Address: status.network_up ? status.address : "Offline",
        Display: `${status.display.toUpperCase()} · ${status.display_enabled ? "Enabled" : "Off"}`,
        MQTT: !status.mqtt_enabled ? "Off" : (status.mqtt_online ? "Connected" : "Not connected")
            + (!status.mqtt_tls ? "" : status.mqtt_verified ? " · TLS" : " · TLS, certificate not checked"),
        Firmware: status.firmware,
        "Active OTA slot": status.slot,
        "Bootloader rollback": status.rollback ? "Supported" : "USB flash required",
        Uptime: duration(status.uptime_s),
        "Free memory": `${kb(status.memory.free)} · lowest ${kb(status.memory.lowest_free)}`,
        "Largest free block": kb(status.memory.largest_block),
    });
    const progress = status.ota_progress;
    el("ota-status").hidden = !progress;
    if (progress?.total) {
        const percent = Math.min(100, Math.floor(100 * progress.written / progress.total));
        el("ota-progress").value = percent;
        el("ota-detail").textContent = `Writing firmware · ${percent}%`;
    } else if (progress) {
        el("ota-progress").removeAttribute("value");
        el("ota-detail").textContent = `Writing firmware · ${kb(progress.written)}`;
    }
    el("status-error").hidden = true;
    showAccess();
    loadSettingsIfVisible();
}

async function refreshStatus() {
    const credential = token;
    try {
        const next = await api("status", {credential, signal: AbortSignal.timeout(4000)});
        if (credential === token) showStatus(next);
        return next;
    } catch (_error) {
        el("mode").textContent = "Not answering";
        el("mode").dataset.state = "bad";
        el("status-error").textContent = "The clock does not answer";
        el("status-error").hidden = false;
        return null;
    }
}

const settingFields = () => [...forms.settings.elements].filter((field) => field.name);

async function loadSettings() {
    const credential = token;
    try {
        const settings = await api("settings", {credential});
        if (credential !== token || !status?.admin) return;
        for (const field of settingFields()) {
            if (field.type === "checkbox") field.checked = settings[field.name];
            else field.value = settings[field.name] ?? "";
        }
        el("wifi_open").checked = false;
        el("token_remove").checked = false;
        showStored(el("wifi_pass"), settings.wifi_pass_set);
        // Always empty: the clock has only a hash of the token, and this field is for a new one.
        showStored(el("admin_token"), false);
        savedBroker = settings.mqtt_url;
        el("mqtt_password").dataset.moved = "";
        showStored(el("mqtt_password"), settings.mqtt_password_set);
        showVerify();
        el("mqtt-details").open = Boolean(settings.mqtt_ca);
        el("network-details").open = settings.wifi_wpa2ent || !settings.v4dhcp;
        describeZone();
        forms.settings.querySelector("fieldset").disabled = false;
        settingsLoaded = true;
        forms.settings.querySelector(".form-status")?.remove();
        if (location.pathname === "/settings" && location.hash === "#admin_token") el("admin_token").focus();
    } catch (error) {
        if (credential !== token) return;
        if (error.status === 401) lockSession();
        else setStatus(forms.settings, "error", error.message);
    }
}

function readSettings() {
    const settings = {};
    for (const field of settingFields()) {
        if (field.type === "checkbox") settings[field.name] = field.checked;
        else if (field.type === "number") settings[field.name] = Number(field.value);
        // Only a new secret is sent. An empty one would erase what is saved, which has checkboxes of its own unless the
        // secret is optional. The eye changes the type of the field, so the type does not tell which ones are secret.
        else if (!("secret" in field.dataset)) settings[field.name] = field.value;
        else if (!field.dataset.stored && (field.value || "optional" in field.dataset)) settings[field.name] = field.value;
    }
    if (el("wifi_open").checked) settings.wifi_pass = "";
    if (el("token_remove").checked) settings.admin_token = "";
    return settings;
}

const plain = (text) => text.trim().toLowerCase().replaceAll("_", " ");

/** Shows the rule of the zone in the field, and other cities that follow it. */
function describeZone() {
    const typed = plain(el("tz").value);
    const named = TIME_ZONES.find(([name]) => plain(name) === typed)
        ?? TIME_ZONES.find(([name]) => plain(name.split("/").pop()) === typed);
    const rule = named ? named[1] : el("tz").value.trim();
    const cities = [...new Set(TIME_ZONES.filter(([name, other]) => other === rule && AREAS.test(name))
        .map(([name]) => name.split("/").pop().replaceAll("_", " ")))].sort();
    const more = cities.length > 6 ? ` and ${cities.length - 6} more` : "";
    const same = cities.length ? `Same time as ${cities.slice(0, 6).join(", ")}${more}.` : "";
    el("tz-hint").textContent = named ? `${named[0]}, ${rule}. ${same}`
        : same || "Pick a zone such as Europe/Helsinki, or enter a POSIX TZ rule.";
}

function setupZoneSuggestions() {
    const input = el("tz");
    const list = el("zones");
    const names = TIME_ZONES.map(([name]) => ({name, search: plain(name)}));
    let active = -1;

    function close() {
        list.hidden = true;
        input.setAttribute("aria-expanded", "false");
        input.removeAttribute("aria-activedescendant");
        active = -1;
    }

    function show() {
        close();
        const query = plain(input.value);
        const matches = names.filter(({search}) => search.includes(query)).slice(0, 12);
        if (!matches.length) return;
        list.replaceChildren(...matches.map(({name}, index) => {
            const option = document.createElement("li");
            option.id = `tz-option-${index}`;
            option.setAttribute("role", "option");
            option.setAttribute("aria-selected", "false");
            option.dataset.name = name;
            option.textContent = name.replaceAll("_", " ");
            return option;
        }));
        list.scrollTop = 0;
        list.hidden = false;
        input.setAttribute("aria-expanded", "true");
    }

    function choose(option) {
        input.value = option.dataset.name;
        describeZone();
        close();
    }

    input.addEventListener("input", () => {
        describeZone();
        show();
    });
    input.addEventListener("blur", close);
    input.addEventListener("keydown", (event) => {
        if (event.isComposing) return;
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            if (list.hidden) show();
            if (list.hidden) return;
            event.preventDefault();
            const count = list.children.length;
            list.children[active]?.setAttribute("aria-selected", "false");
            active = event.key === "ArrowDown" ? (active + 1) % count : (active <= 0 ? count - 1 : active - 1);
            const option = list.children[active];
            option.setAttribute("aria-selected", "true");
            input.setAttribute("aria-activedescendant", option.id);
            option.scrollIntoView({block: "nearest"});
        } else if (event.key === "Enter" && active >= 0) {
            event.preventDefault();
            choose(list.children[active]);
        } else if (event.key === "Escape" && !list.hidden) {
            event.preventDefault();
            close();
        }
    });
    // Keep focus on the input until click selects the option.
    list.addEventListener("mousedown", (event) => event.preventDefault());
    list.addEventListener("click", (event) => {
        const option = event.target.closest("[role='option']");
        if (option) choose(option);
    });
}

/** Waits for the clock to come back after a restart. */
async function waitForRestart(before) {
    const deadline = Date.now() + 150e3;
    while (Date.now() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 3000));
        const next = await refreshStatus();
        if (next && !next.updating && next.uptime_s < before) return next;
    }
    return null;
}

onSubmit("login", "Checking…", async () => {
    const candidate = el("token").value;
    const next = await api("status", {credential: candidate, signal: AbortSignal.timeout(4000)});
    if (!next.admin) throw new Error("The admin token is not valid");
    setToken(candidate);
    showStored(el("token"), false);
    showStatus(next);
    return "Unlocked";
});

onSubmit("message", "Sending…", async (form) => {
    await send("message", {msg: el("msg").value});
    form.reset();
    return "Message sent";
});

onSubmit("settings", "Saving…", async () => {
    const settings = readSettings();
    const reply = await send("settings", settings, "PATCH");
    restarting = {uptime: status.uptime_s, until: Date.now() + 60e3};
    if ("admin_token" in settings) setToken(settings.admin_token);
    showStored(el("admin_token"), false);
    showStored(el("wifi_pass"), reply.settings.wifi_pass_set);
    savedBroker = reply.settings.mqtt_url;
    showStored(el("mqtt_password"), reply.settings.mqtt_password_set);
    return "Saved. The clock restarts now, perhaps at another address. Reload this page in a moment.";
});

onSubmit("firmware", "Updating. The display shows the progress…", async (form) => {
    const file = el("image").files[0];
    const url = el("url").value.trim();
    const force = el("force").checked;
    if (!file && !url) throw new Error("Choose a firmware file or enter a URL");
    const ca_pem = el("ca_pem").value.trim();
    const insecure = el("insecure").checked;
    const warning = !file && insecure && /^https:/i.test(url)
        ? "WARNING: The server's certificate is not checked, so the clock cannot tell who sends the firmware.\n\n"
        : "";
    if (!confirm(`${warning}Update the firmware from ${file ? file.name : url} and restart the clock?`)) return null;
    const before = await api("status");
    const reply = file
        ? await api(`firmware?force=${force}`, {
            method: "POST", headers: {"Content-Type": "application/octet-stream"}, body: file,
        })
        : await send("firmware/url", {url, ca_pem, insecure, force});
    setStatus(form, "busy", `Version ${reply.version} written. Waiting for the clock to restart…`);
    const status = await waitForRestart(before.uptime_s + 10);
    if (!status) throw new Error("The clock has not come back. It may have another address, or need a visit.");
    if (status.slot === before.slot) throw new Error("The new firmware did not work, and the previous one is back.");
    form.reset();
    return `Now running version ${status.firmware}`;
});

onSubmit("restart", "Restarting…", async () => {
    if (!confirm("Restart the clock?")) return null;
    await send("restart", {});
    return "The clock is restarting";
});

onSubmit("factory-reset", "Erasing…", async (form) => {
    if (el("reset-confirm").value.trim().toLowerCase() !== status?.device.toLowerCase()) {
        throw new Error("Enter the device ID shown above");
    }
    await send("factory-reset", {});
    form.reset();
    return "Settings erased. Press the button on the clock briefly to set it up again.";
});

el("lock").addEventListener("click", () => {
    lockSession();
    el("token").focus();
});

for (const link of document.querySelectorAll("[data-page-link]")) {
    link.addEventListener("click", (event) => {
        if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
        event.preventDefault();
        if (link.href !== location.href) history.pushState(null, "", link.href);
        window.scrollTo(0, 0);
        loadCurrentPage();
    });
}
window.addEventListener("popstate", loadCurrentPage);
addEyes();
el("mqtt_url").addEventListener("input", () => {
    followBroker();
    showVerify();
});
el("mqtt_verify").addEventListener("change", showVerify);
// A field that needs attention may be in a closed part of the form.
document.addEventListener("invalid", ({target}) => {
    const details = target.closest("details");
    if (details) details.open = true;
}, true);
setupZoneSuggestions();
loadCurrentPage();
refreshStatus();
setInterval(() => { if (!document.hidden) refreshStatus(); }, 10e3);
setInterval(() => { if (!document.hidden && !el("overview").hidden) showClock(); }, 1000);
