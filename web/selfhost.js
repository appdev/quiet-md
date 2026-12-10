// A save is kept until the server acknowledges it. Reloads can replay the same request ID.
let database;
let busy = false;
let shown;
let libraryRevision;

function db() {
  database ??= new Promise((resolve, reject) => {
    const request = indexedDB.open("quiet-selfhost", 1);
    request.onupgradeneeded = () => request.result.createObjectStore("drafts");
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
  return database;
}

async function run(mode, operation) {
  const storage = await db();
  return new Promise((resolve, reject) => {
    const tx = storage.transaction("drafts", mode);
    const request = operation(tx.objectStore("drafts"));
    tx.oncomplete = () => resolve(request.result);
    tx.onabort = () => reject(tx.error);
  });
}

export function drafts() { return run("readonly", store => store.getAll()); }
export function keep(id, body) { return run("readwrite", store => store.put(body, id)); }
export function forget(id) { return run("readwrite", store => store.delete(id)); }

export function setLibraryRevision(revision) {
  libraryRevision = revision;
  document.getElementById("server-update")?.replaceChildren();
}

export function showLibraryUpdate(revision) {
  const update = document.getElementById("server-update");
  if (!update || busy || document.hidden || !libraryRevision || revision === libraryRevision || update.firstChild) return;
  const reload = document.createElement("button");
  reload.type = "button";
  reload.textContent = navigator.language.startsWith("zh") ? "服务器笔记已更新 · 刷新" : "Server notes updated · Reload";
  reload.addEventListener("click", () => location.reload());
  update.append(reload);
}

export function guardExit(flush) {
  window.addEventListener("beforeunload", event => {
    flush();
    if (busy) { event.preventDefault(); event.returnValue = ""; }
  });
}

export function saveStatus(pending, message, recovery) {
  busy = pending;
  const key = JSON.stringify([message, recovery]);
  if (shown === key) return;
  shown = key;
  const status = document.getElementById("server-save");
  if (!status) return;
  status.textContent = message;
  if (!recovery) return;
  const download = document.createElement("button");
  download.type = "button";
  download.textContent = "Download pending saves";
  download.style.pointerEvents = "auto";
  download.addEventListener("click", async () => {
    try {
      const data = (await drafts()).map(body => JSON.parse(body));
      const url = URL.createObjectURL(new Blob([JSON.stringify(data)], { type: "application/json" }));
      const file = document.createElement("a");
      file.href = url;
      file.download = "quiet-pending-saves.json";
      file.click();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
    } catch (error) {
      status.textContent = "Could not read browser drafts. Keep this tab open and copy your unsaved edits.";
      console.error(error);
    }
  });
  status.append(" ", download);
}
