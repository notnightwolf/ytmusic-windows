// App settings inside the page: the gear at the top right of the nav bar or
// "Settings" in the tray open a dialog. Values come from Rust
// (window.__ytmwSettings.update), changes go back via IPC. Everything lives in shadow
// DOMs so the styles of YouTube Music and the app do not mix.
(() => {
  if (window.__ytmwSettings || window.top !== window) return;

  const send = (msg) => {
    try {
      window.ipc.postMessage(JSON.stringify(msg));
    } catch (_) {}
  };

  const ITEMS = [
    ["adblock", "Block ads", "The page reloads when you switch this."],
    ["close_to_tray", "Close to tray", "Music keeps playing when you close the window."],
    ["resume_last_track", "Resume last song", "Opens the last song where you left off."],
    ["taskbar_progress", "Taskbar progress", "Shows the song progress on the taskbar button."],
    ["discord_rpc", "Discord status", "Shows in Discord what you are listening to."],
    ["auto_update", "Automatic updates", "New versions are installed when you quit the app."],
  ];

  // Material icon "settings" (Apache 2.0).
  const GEAR_PATH =
    "M19.14 12.94c.04-.3.06-.61.06-.94 0-.32-.02-.64-.07-.94l2.03-1.58a.49.49 0 0 0 .12-.61l-1.92-3.32a.49.49 0 0 0-.59-.22l-2.39.96c-.5-.38-1.03-.7-1.62-.94l-.36-2.54a.48.48 0 0 0-.48-.41h-3.84c-.24 0-.43.17-.47.41l-.36 2.54c-.59.24-1.13.57-1.62.94l-2.39-.96a.49.49 0 0 0-.59.22L2.74 8.87c-.12.21-.08.47.12.61l2.03 1.58c-.05.3-.09.63-.09.94s.02.64.07.94l-2.03 1.58a.49.49 0 0 0-.12.61l1.92 3.32c.12.22.37.29.59.22l2.39-.96c.5.38 1.03.7 1.62.94l.36 2.54c.05.24.24.41.48.41h3.84c.24 0 .44-.17.47-.41l.36-2.54c.59-.24 1.13-.56 1.62-.94l2.39.96c.22.08.47 0 .59-.22l1.92-3.32c.12-.22.07-.47-.12-.61l-2.01-1.58zM12 15.6A3.6 3.6 0 1 1 12 8.4a3.6 3.6 0 0 1 0 7.2z";

  // GitHub mark (Octicons "mark-github", MIT).
  const GITHUB_PATH =
    "M8 0c4.42 0 8 3.58 8 8a8.013 8.013 0 0 1-5.45 7.59c-.4.08-.55-.17-.55-.38 0-.27.01-1.13.01-2.2 0-.75-.25-1.23-.54-1.48 1.78-.2 3.65-.88 3.65-3.95 0-.88-.31-1.59-.82-2.15.08-.2.36-1.02-.08-2.12 0 0-.67-.22-2.2.82-.64-.18-1.32-.27-2-.27-.68 0-1.36.09-2 .27-1.53-1.03-2.2-.82-2.2-.82-.44 1.1-.16 1.92-.08 2.12-.51.56-.82 1.28-.82 2.15 0 3.06 1.86 3.75 3.64 3.95-.23.2-.44.55-.51 1.07-.46.21-1.61.55-2.33-.66-.15-.24-.6-.83-1.23-.82-.67.01-.27.38.01.53.34.19.73.9.82 1.13.16.45.68 1.31 2.69.94 0 .67.01 1.3.01 1.49 0 .21-.15.45-.55.38A7.995 7.995 0 0 1 0 8c0-4.42 3.58-8 8-8Z";

  // YouTube enforces Trusted Types (HTML from strings is forbidden), so everything uses createElement.
  function h(tag, attrs = {}, ...children) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) {
      if (k === "text") el.textContent = v;
      else el.setAttribute(k, v);
    }
    el.append(...children);
    return el;
  }

  function icon(d, viewBox, size) {
    const NS = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(NS, "svg");
    svg.setAttribute("viewBox", viewBox);
    svg.setAttribute("width", String(size));
    svg.setAttribute("height", String(size));
    svg.setAttribute("aria-hidden", "true");
    const path = document.createElementNS(NS, "path");
    path.setAttribute("fill", "currentColor");
    path.setAttribute("d", d);
    svg.append(path);
    return svg;
  }

  const DIALOG_CSS = `
    .backdrop { position: fixed; inset: 0; z-index: 2147483647; display: flex; align-items: center;
      justify-content: center; background: rgba(0, 0, 0, .6);
      font-family: "YouTube Sans", Roboto, Arial, sans-serif; color: #fff; }
    .panel { box-sizing: border-box; width: min(500px, calc(100vw - 48px)); max-height: calc(100vh - 48px);
      overflow: auto; padding: 24px 24px 18px; border-radius: 12px; background: #212121;
      box-shadow: 0 8px 40px rgba(0, 0, 0, .6); }
    h2 { margin: 0 0 12px; font-size: 20px; font-weight: 600; letter-spacing: .2px; }
    .row { display: flex; align-items: center; gap: 20px; padding: 14px 0; cursor: pointer;
      border-top: 1px solid rgba(255, 255, 255, .1); }
    .row[hidden] { display: none; }
    .text { flex: 1; min-width: 0; }
    .label { font-size: 15px; line-height: 20px; }
    .desc { margin-top: 3px; font-size: 13px; line-height: 18px; color: #aaa; }
    .switch { position: relative; flex: none; width: 40px; height: 22px; padding: 0; border: 0;
      border-radius: 11px; background: #555; cursor: pointer; transition: background .15s; }
    .switch::after { content: ""; position: absolute; top: 3px; left: 3px; width: 16px; height: 16px;
      border-radius: 50%; background: #fff; transition: transform .15s; }
    .switch[aria-checked="true"] { background: #3ea6ff; }
    .switch[aria-checked="true"]::after { transform: translateX(18px); }
    .switch:disabled { opacity: .5; cursor: default; }
    .switch:focus-visible, .done:focus-visible { outline: 2px solid #fff; outline-offset: 2px; }
    footer { display: flex; align-items: center; justify-content: space-between; gap: 16px;
      margin-top: 8px; padding-top: 14px; border-top: 1px solid rgba(255, 255, 255, .1);
      font-size: 12px; color: #888; }
    .done { flex: none; padding: 9px 18px; border: 0; border-radius: 18px; background: #fff;
      color: #0f0f0f; font: inherit; font-size: 14px; font-weight: 500; cursor: pointer; }
    .done:hover { background: #d9d9d9; }
    .info { flex: 1; min-width: 0; }
    .update { flex: none; padding: 8px 14px; border: 1px solid rgba(255, 255, 255, .25); border-radius: 18px;
      background: transparent; color: #fff; font: inherit; font-size: 13px; cursor: pointer; }
    .update:hover { background: rgba(255, 255, 255, .1); }
    .update.ready { border-color: #3ea6ff; background: #3ea6ff; color: #0f0f0f; font-weight: 500; }
    .update[hidden] { display: none; }
    .update:focus-visible, .github:focus-visible { outline: 2px solid #fff; outline-offset: 2px; }
    .github { flex: none; display: flex; align-items: center; gap: 6px; padding: 7px 12px;
      border: 1px solid rgba(255, 255, 255, .25); border-radius: 18px; background: transparent;
      color: #fff; font: inherit; font-size: 13px; cursor: pointer; }
    .github:hover { background: rgba(255, 255, 255, .1); }
    .github[hidden] { display: none; }`;

  const BUTTON_CSS = `
    button { display: flex; align-items: center; justify-content: center; width: 40px; height: 40px;
      margin: 0 8px 0 0; padding: 0; border: 0; border-radius: 50%; background: transparent;
      color: #fff; cursor: pointer; }
    button:hover { background: rgba(255, 255, 255, .1); }
    button:focus-visible { outline: 2px solid #fff; }`;

  let settings = null;
  let dialog = null;

  function buildDialog() {
    const host = document.createElement("ytmw-settings");
    const root = host.attachShadow({ mode: "open" });
    const rows = ITEMS.map(([key, label, desc]) =>
      h("div", { class: "row", "data-key": key },
        h("div", { class: "text" }, h("div", { class: "label", id: "l-" + key, text: label }), h("div", { class: "desc", text: desc })),
        h("button", { class: "switch", role: "switch", "aria-labelledby": "l-" + key, "aria-checked": "false" }),
      ),
    );
    root.append(
      h("style", { text: DIALOG_CSS }),
      h("div", { class: "backdrop" },
        h("div", { class: "panel", role: "dialog", "aria-modal": "true", "aria-labelledby": "t" },
          h("h2", { id: "t", text: "App settings" }),
          ...rows,
          h("footer", {},
            h("span", { class: "info" }),
            h("button", { class: "github", title: "Source code on GitHub", hidden: "" }, icon(GITHUB_PATH, "0 0 16 16", 16), "GitHub"),
            h("button", { class: "update", hidden: "" }),
            h("button", { class: "done", text: "Done" }),
          ),
        ),
      ),
    );
    root.querySelector(".backdrop").addEventListener("click", (e) => {
      if (e.target === e.currentTarget) close();
    });
    root.querySelector(".done").addEventListener("click", close);
    // Opens in the default browser (the app sends new windows there).
    root.querySelector(".github").addEventListener("click", () => {
      if (settings && settings.repo_url) window.open(settings.repo_url, "_blank");
    });
    root.querySelector(".update").addEventListener("click", () => {
      if (!settings) return;
      send({ type: settings.update_ready ? "update_restart" : "update_check" });
    });
    for (const row of root.querySelectorAll(".row")) {
      row.addEventListener("click", () => toggle(row.dataset.key));
    }
    return { host, root };
  }

  function toggle(key) {
    if (!settings || !(key in settings)) return;
    settings[key] = !settings[key]; // show right away; Rust confirms with update()
    render();
    send({ type: "setting", key, value: settings[key] });
  }

  function render() {
    if (!dialog) return;
    const r = dialog.root;
    for (const row of r.querySelectorAll(".row")) {
      const key = row.dataset.key;
      const sw = row.querySelector(".switch");
      sw.disabled = !settings;
      sw.setAttribute("aria-checked", String(!!(settings && settings[key])));
      row.hidden =
        !!settings &&
        ((key === "taskbar_progress" && !settings.taskbar_available) || (key === "auto_update" && !settings.update_supported));
    }
    // Portable .exe / no update source: no update status at all.
    const status = settings && settings.update_supported && settings.update_status;
    r.querySelector(".info").textContent = settings ? `Version ${settings.version}` + (status ? ` · ${status}` : "") : "";
    r.querySelector(".github").hidden = !(settings && settings.repo_url);
    const update = r.querySelector(".update");
    update.hidden = !(settings && settings.update_supported);
    update.classList.toggle("ready", !!(settings && settings.update_ready));
    update.textContent = settings && settings.update_ready ? "Restart to update" : "Check for updates";
  }

  const isOpen = () => !!(dialog && dialog.host.isConnected);

  function open() {
    if (!dialog) dialog = buildDialog();
    if (!isOpen()) document.documentElement.appendChild(dialog.host);
    render();
    send({ type: "settings_get" });
    dialog.root.querySelector(".done").focus();
  }

  function close() {
    if (isOpen()) dialog.host.remove();
  }

  function ensureButton() {
    const right = document.querySelector("ytmusic-nav-bar #right-content");
    if (!right || right.querySelector("ytmw-settings-button")) return;
    const host = document.createElement("ytmw-settings-button");
    const root = host.attachShadow({ mode: "open" });
    const button = h("button", { title: "App settings", "aria-label": "App settings" }, icon(GEAR_PATH, "0 0 24 24", 24));
    button.addEventListener("click", open);
    root.append(h("style", { text: BUTTON_CSS }), button);
    host.style.display = "flex";
    right.prepend(host);
  }

  document.addEventListener(
    "keydown",
    (e) => {
      // Escape closes the open dialog (standard dialog behavior, not a shortcut).
      if (e.key === "Escape" && isOpen()) {
        e.preventDefault();
        e.stopPropagation();
        close();
      }
    },
    true,
  );

  window.__ytmwSettings = {
    open,
    close,
    update(s) {
      settings = s;
      render();
    },
  };

  setInterval(ensureButton, 1000);
})();
