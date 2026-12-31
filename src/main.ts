import "./styles.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { DEMO_SUMMARY } from "./mockData";
import type {
  AppEntry,
  AppFormat,
  CleanResult,
  OperationProgress,
  ScanSummary,
  UninstallRequest,
} from "./types";

type CategoryFilter =
  | "all"
  | "appimage"
  | "system"
  | "sandbox"
  | "installer"
  | "orphan";

type SortMode = "cache" | "size" | "name";

interface AppState {
  summary: ScanSummary | null;
  loading: boolean;
  busy: boolean;
  filter: CategoryFilter;
  search: string;
  sort: SortMode;
  onlyWithCache: boolean;
  moveToTrash: boolean;
  darkTheme: boolean;
  selectedId: string | null;
  checkedPaths: Set<string>;
  confirmApp: AppEntry | null;
  confirmBulkCache: boolean;
  includeCacheOnDelete: boolean;
  includeConfigOnDelete: boolean;
  progress: OperationProgress | null;
  toast: string | null;
}

const state: AppState = {
  summary: null,
  loading: true,
  busy: false,
  filter: "all",
  search: "",
  sort: "cache",
  onlyWithCache: false,
  moveToTrash: true,
  darkTheme: false,
  selectedId: null,
  checkedPaths: new Set(),
  confirmApp: null,
  confirmBulkCache: false,
  includeCacheOnDelete: true,
  includeConfigOnDelete: false,
  progress: null,
  toast: null,
};

let toastTimer: number | null = null;
let progressListenerStarted = false;

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(
    Math.floor(Math.log(bytes) / Math.log(1024)),
    units.length - 1
  );
  const val = bytes / Math.pow(1024, idx);
  return `${val >= 100 || idx === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
}

function showToast(msg: string) {
  state.toast = msg;
  render();
  if (toastTimer !== null) {
    window.clearTimeout(toastTimer);
  }
  toastTimer = window.setTimeout(() => {
    state.toast = null;
    render();
  }, 4200);
}

function matchesCategory(fmt: AppFormat, filter: CategoryFilter): boolean {
  switch (filter) {
    case "all":
      return true;
    case "appimage":
      return fmt === "AppImage";
    case "system":
      return fmt === "Deb" || fmt === "MacApp" || fmt === "Exe";
    case "sandbox":
      return fmt === "Flatpak" || fmt === "Snap";
    case "installer":
      return fmt === "Installer" || fmt === "Dmg";
    case "orphan":
      return fmt === "OrphanCache";
  }
}

function getFilteredApps(): AppEntry[] {
  const apps = state.summary?.apps ?? [];
  const q = state.search.trim().toLowerCase();

  const filtered = apps.filter((app) => {
    if (!matchesCategory(app.format, state.filter)) return false;
    if (state.onlyWithCache && app.cache_size_bytes === 0) return false;
    if (q) {
      const hay = `${app.name} ${app.format_label} ${app.install_path} ${
        app.package_id ?? ""
      }`.toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  });

  return filtered.sort((a, b) => {
    if (state.sort === "cache") {
      return (
        b.cache_size_bytes - a.cache_size_bytes ||
        b.app_size_bytes - a.app_size_bytes ||
        a.name.localeCompare(b.name)
      );
    }
    if (state.sort === "size") {
      return (
        b.app_size_bytes +
        b.cache_size_bytes -
        (a.app_size_bytes + a.cache_size_bytes)
      );
    }
    return a.name.localeCompare(b.name);
  });
}

function selectApp(app: AppEntry | null) {
  state.selectedId = app ? app.id : null;
  state.checkedPaths = new Set();
  if (app) {
    for (const c of app.cache_entries) {
      state.checkedPaths.add(c.path);
    }
  }
  render();
}

function updateProgressDom(p: OperationProgress) {
  state.progress = p;
  const fill = document.getElementById("progress-fill");
  if (!fill) {
    render();
    return;
  }
  const titleEl = document.getElementById("progress-title");
  const pctEl = document.getElementById("progress-percent");
  const msgEl = document.getElementById("progress-message");
  const stepEl = document.getElementById("progress-step");

  if (titleEl) {
    titleEl.textContent =
      p.phase === "clean"
        ? `Limpando ${p.app_name}`
        : `Removendo ${p.app_name}`;
  }
  fill.classList.toggle("indeterminate", p.indeterminate);
  fill.style.width = `${p.indeterminate ? 42 : Math.max(0, Math.min(100, p.percent))}%`;
  if (pctEl) {
    pctEl.textContent = p.indeterminate ? "..." : `${p.percent}%`;
  }
  if (msgEl) {
    msgEl.textContent = p.message;
  }
  if (stepEl) {
    stepEl.textContent = p.total > 0 ? `${Math.min(p.current + (p.phase === "done" ? 0 : 1), p.total)}/${p.total}` : "";
  }
}

async function setupProgressListener() {
  if (!isTauriRuntime() || progressListenerStarted) return;
  progressListenerStarted = true;
  try {
    await listen<OperationProgress>("operation-progress", (event) => {
      updateProgressDom(event.payload);
    });
  } catch {
    progressListenerStarted = false;
  }
}

function recalcSummaryTotals() {
  if (!state.summary) return;
  state.summary.total_apps = state.summary.apps.length;
  state.summary.total_app_bytes = state.summary.apps.reduce(
    (sum, a) => sum + a.app_size_bytes,
    0
  );
  state.summary.total_cache_bytes = state.summary.apps.reduce(
    (sum, a) => sum + a.cache_size_bytes,
    0
  );
}

async function scanApps(showLoadingState = true) {
  if (showLoadingState) {
    state.loading = true;
    render();
  }

  try {
    if (isTauriRuntime()) {
      state.summary = await invoke<ScanSummary>("scan_system_apps");
    } else {
      state.summary = structuredClone(DEMO_SUMMARY);
    }

    if (state.selectedId) {
      const updated =
        state.summary.apps.find((a) => a.id === state.selectedId) ?? null;
      selectApp(updated);
      return;
    }
  } catch (err) {
    showToast(`Erro ao escanear: ${String(err)}`);
  } finally {
    state.loading = false;
    render();
  }
}

async function clearCachePaths(paths: string[], label: string) {
  if (paths.length === 0 || state.busy) return;
  state.busy = true;
  state.progress = {
    phase: "clean",
    app_name: label,
    message: `Preparando limpeza de ${paths.length} item(ns)...`,
    current: 0,
    total: paths.length,
    percent: 5,
    indeterminate: false,
  };
  render();

  try {
    if (isTauriRuntime()) {
      const res = await invoke<CleanResult>("clear_cache_paths", {
        paths,
        moveToTrash: state.moveToTrash,
        label,
      });
      updateProgressDom({
        phase: "clean",
        app_name: label,
        message: "Atualizando lista de aplicativos...",
        current: paths.length,
        total: paths.length,
        percent: 98,
        indeterminate: true,
      });
      await scanApps(false);
      showToast(
        `${label}: ${formatBytes(res.freed_bytes)} liberados (${res.removed_paths.length} item(ns)).`
      );
    } else {
      // Preview mode simulation
      let freed = 0;
      if (state.summary) {
        for (const app of state.summary.apps) {
          app.cache_entries = app.cache_entries.filter((c) => {
            if (paths.includes(c.path)) {
              freed += c.size_bytes;
              return false;
            }
            return true;
          });
          app.cache_size_bytes = app.cache_entries.reduce(
            (sum, c) => sum + c.size_bytes,
            0
          );
        }
        recalcSummaryTotals();
      }
      showToast(`${label} (preview): ${formatBytes(freed)} liberados.`);
    }
  } catch (err) {
    showToast(`Erro ao limpar cache: ${String(err)}`);
  } finally {
    state.progress = null;
    state.busy = false;
    render();
  }
}

async function confirmDeleteApp() {
  const app = state.confirmApp;
  if (!app || state.busy) return;

  const extraPaths: string[] = [];
  if (state.includeCacheOnDelete) {
    extraPaths.push(...app.cache_entries.map((c) => c.path));
    extraPaths.push(...app.integration_entries.map((i) => i.path));
  }
  if (state.includeConfigOnDelete) {
    extraPaths.push(...app.config_entries.map((c) => c.path));
  }

  const totalSteps =
    (app.uninstall_method !== "CacheOnly" ? 1 : 0) + extraPaths.length;

  state.busy = true;
  state.confirmApp = null;
  state.progress = {
    phase: "uninstall",
    app_name: app.name,
    message: `Iniciando remoção de ${app.name}...`,
    current: 0,
    total: Math.max(1, totalSteps),
    percent: 5,
    indeterminate: true,
  };
  render();

  try {
    if (isTauriRuntime()) {
      const request: UninstallRequest = {
        app_id: app.id,
        name: app.name,
        install_path: app.install_path,
        package_id: app.package_id,
        uninstall_method: app.uninstall_method,
        uninstall_command: app.uninstall_command,
        move_to_trash: state.moveToTrash,
        extra_paths_to_delete: extraPaths,
      };
      const res = await invoke<CleanResult>("uninstall_or_delete_app", {
        request,
      });

      // Remove immediately from local list for snappy feedback
      if (state.summary) {
        state.summary.apps = state.summary.apps.filter((a) => a.id !== app.id);
        recalcSummaryTotals();
      }
      if (state.selectedId === app.id) {
        state.selectedId = null;
      }

      updateProgressDom({
        phase: "uninstall",
        app_name: app.name,
        message: "Atualizando lista de aplicativos...",
        current: Math.max(1, totalSteps),
        total: Math.max(1, totalSteps),
        percent: 98,
        indeterminate: true,
      });
      await scanApps(false);
      showToast(
        `${res.message} (${formatBytes(res.freed_bytes)} recuperados).`
      );
    } else {
      await new Promise((r) => window.setTimeout(r, 400));
      if (state.summary) {
        state.summary.apps = state.summary.apps.filter((a) => a.id !== app.id);
        recalcSummaryTotals();
      }
      if (state.selectedId === app.id) {
        state.selectedId = null;
      }
      showToast(`"${app.name}" removido (modo preview).`);
    }
  } catch (err) {
    showToast(`Falha ao remover "${app.name}": ${String(err)}`);
  } finally {
    state.progress = null;
    state.busy = false;
    render();
  }
}

async function openFolder(path: string) {
  if (!isTauriRuntime()) {
    showToast(`Caminho: ${path}`);
    return;
  }
  try {
    await invoke("open_in_file_manager", { path });
  } catch (err) {
    showToast(`Não foi possível abrir a pasta: ${String(err)}`);
  }
}

function getCategoryCounts(): Record<CategoryFilter, number> {
  const apps = state.summary?.apps ?? [];
  const counts: Record<CategoryFilter, number> = {
    all: apps.length,
    appimage: 0,
    system: 0,
    sandbox: 0,
    installer: 0,
    orphan: 0,
  };
  for (const app of apps) {
    if (matchesCategory(app.format, "appimage")) counts.appimage++;
    if (matchesCategory(app.format, "system")) counts.system++;
    if (matchesCategory(app.format, "sandbox")) counts.sandbox++;
    if (matchesCategory(app.format, "installer")) counts.installer++;
    if (matchesCategory(app.format, "orphan")) counts.orphan++;
  }
  return counts;
}

function render() {
  document.documentElement.setAttribute(
    "data-theme",
    state.darkTheme ? "dark" : "light"
  );

  const root = document.getElementById("app");
  if (!root) return;

  const apps = getFilteredApps();
  const counts = getCategoryCounts();
  const selectedApp =
    state.summary?.apps.find((a) => a.id === state.selectedId) ?? null;

  const totalCache = state.summary?.total_cache_bytes ?? 0;
  const totalAppSize = state.summary?.total_app_bytes ?? 0;
  const totalApps = state.summary?.total_apps ?? 0;
  const platformLabel = state.summary?.platform ?? "detectando...";

  const categories: { id: CategoryFilter; label: string }[] = [
    { id: "all", label: "Todos" },
    { id: "appimage", label: "AppImage" },
    { id: "system", label: "DEB / Sistema" },
    { id: "sandbox", label: "Flatpak & Snap" },
    { id: "installer", label: "DMG / EXE / Instaladores" },
    { id: "orphan", label: "Caches Órfãos & Mounts" },
  ];

  root.innerHTML = `
    <div class="shell ${selectedApp ? "with-inspector" : ""}">
      <aside class="sidebar">
        <div class="brand">
          <div class="brand-title">
            <div class="brand-mark" aria-hidden="true">
              <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round">
                <rect x="3" y="3" width="7" height="7" rx="1.5"/>
                <rect x="14" y="3" width="7" height="7" rx="1.5"/>
                <rect x="3" y="14" width="7" height="7" rx="1.5"/>
                <path d="M14 17.5h7M17.5 14v7"/>
              </svg>
            </div>
            <div>
              <h1>Apps Manager</h1>
              <span class="brand-sub">${escapeHtml(platformLabel)}</span>
            </div>
          </div>
          <button id="theme-toggle" class="btn btn-icon" title="Alternar tema">
            ${state.darkTheme ? "☀" : "☾"}
          </button>
        </div>

        <div class="summary-box">
          <div class="summary-row">
            <span class="summary-label">Aplicativos</span>
            <span class="summary-value">${totalApps}</span>
          </div>
          <div class="summary-row">
            <span class="summary-label">Espaço dos Apps</span>
            <span class="summary-value">${formatBytes(totalAppSize)}</span>
          </div>
          <div class="summary-row">
            <span class="summary-label">Cache Detectado</span>
            <span class="summary-value cache">${formatBytes(totalCache)}</span>
          </div>
          <button
            id="clean-all-cache-btn"
            class="btn btn-amber"
            ${totalCache === 0 || state.busy ? "disabled" : ""}
          >
            Limpar Todo Cache
          </button>
        </div>

        <div>
          <div class="nav-section-title">Tipos de Aplicativo</div>
          <nav class="nav-list">
            ${categories
              .map(
                (cat) => `
              <button
                class="nav-btn ${state.filter === cat.id ? "active" : ""}"
                data-filter="${cat.id}"
              >
                <span>${escapeHtml(cat.label)}</span>
                <span class="nav-count">${counts[cat.id]}</span>
              </button>
            `
              )
              .join("")}
          </nav>
        </div>

        <div class="sidebar-footer">
          <label class="toggle-label">
            <input type="checkbox" id="trash-toggle" ${
              state.moveToTrash ? "checked" : ""
            } />
            <span>Mover para Lixeira ao apagar</span>
          </label>
        </div>
      </aside>

      <main class="main">
        <header class="toolbar">
          <div class="search-wrap">
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
              <circle cx="11" cy="11" r="8"/>
              <path d="m21 21-4.3-4.3"/>
            </svg>
            <input
              id="search-input"
              class="search-input"
              type="search"
              placeholder="Buscar app, AppImage, pacote ou caminho..."
              value="${escapeHtml(state.search)}"
            />
          </div>

          <label class="toggle-label">
            <input type="checkbox" id="only-cache-toggle" ${
              state.onlyWithCache ? "checked" : ""
            } />
            <span>Só com cache</span>
          </label>

          <select id="sort-select" class="select-control" aria-label="Ordenar por">
            <option value="cache" ${
              state.sort === "cache" ? "selected" : ""
            }>Maior cache</option>
            <option value="size" ${
              state.sort === "size" ? "selected" : ""
            }>Maior tamanho</option>
            <option value="name" ${
              state.sort === "name" ? "selected" : ""
            }>Nome (A–Z)</option>
          </select>

          <button id="rescan-btn" class="btn btn-primary" ${
            state.loading || state.busy ? "disabled" : ""
          }>
            ${state.loading ? "Escaneando..." : "Atualizar"}
          </button>
        </header>

        <div class="list-container">
          ${
            state.loading
              ? `<div class="empty-state"><h3>Escaneando aplicativos e caches...</h3><p>Verificando AppImages, pacotes DEB/Flatpak/Snap, instaladores e pastas de cache.</p></div>`
              : apps.length === 0
              ? `<div class="empty-state"><h3>Nenhum item encontrado</h3><p>Tente limpar a busca ou selecionar outro tipo na barra lateral.</p></div>`
              : `
                <div class="app-table">
                  <div class="app-row header">
                    <div>Aplicativo</div>
                    <div>Tamanho</div>
                    <div>Cache</div>
                    <div style="text-align:right">Ações</div>
                  </div>
                  ${apps
                    .map(
                      (app) => `
                    <div class="app-row ${
                      selectedApp?.id === app.id ? "selected" : ""
                    }" data-app-id="${escapeHtml(app.id)}">
                      <div class="app-info">
                        <span class="format-badge fmt-${app.format}">${escapeHtml(
                        app.format_label
                      )}</span>
                        <div class="app-text">
                          <div class="app-name-line">
                            <span class="app-name">${escapeHtml(app.name)}</span>
                            ${
                              app.version
                                ? `<span class="app-version">v${escapeHtml(
                                    app.version
                                  )}</span>`
                                : ""
                            }
                          </div>
                          <div class="app-path" title="${escapeHtml(
                            app.install_path
                          )}">${escapeHtml(app.install_path)}</div>
                        </div>
                      </div>

                      <div class="size-cell">${
                        app.app_size_bytes > 0
                          ? formatBytes(app.app_size_bytes)
                          : "—"
                      }</div>

                      <div>
                        <span class="cache-pill ${
                          app.cache_size_bytes > 0 ? "has-cache" : "no-cache"
                        }">
                          ${formatBytes(app.cache_size_bytes)}
                        </span>
                      </div>

                      <div class="row-actions">
                        <button
                          class="btn btn-sm btn-amber row-clean-btn"
                          data-app-id="${escapeHtml(app.id)}"
                          ${
                            app.cache_size_bytes === 0 || state.busy
                              ? "disabled"
                              : ""
                          }
                        >
                          Limpar Cache
                        </button>
                        <button
                          class="btn btn-sm btn-danger-soft row-delete-btn"
                          data-app-id="${escapeHtml(app.id)}"
                          ${state.busy ? "disabled" : ""}
                        >
                          ${
                            app.uninstall_method === "CacheOnly"
                              ? "Apagar"
                              : "Desinstalar"
                          }
                        </button>
                      </div>
                    </div>
                  `
                    )
                    .join("")}
                </div>
              `
          }
        </div>
      </main>

      ${
        selectedApp
          ? renderInspector(selectedApp)
          : ""
      }
    </div>

    ${renderModal()}
    ${state.toast ? `<div class="toast">${escapeHtml(state.toast)}</div>` : ""}
  `;

  attachEvents();
}

function renderInspector(app: AppEntry): string {
  const checkedCachePaths = app.cache_entries
    .filter((c) => state.checkedPaths.has(c.path))
    .map((c) => c.path);
  const checkedConfigPaths = app.config_entries
    .filter((c) => state.checkedPaths.has(c.path))
    .map((c) => c.path);
  const totalSelectedPaths = [...checkedCachePaths, ...checkedConfigPaths];

  return `
    <aside class="inspector">
      <div class="inspector-header">
        <div>
          <span class="format-badge fmt-${app.format}">${escapeHtml(
            app.format_label
          )}</span>
          <h2 style="margin-top:8px">${escapeHtml(app.name)}</h2>
          ${
            app.package_id
              ? `<div class="app-path">${escapeHtml(app.package_id)}</div>`
              : ""
          }
        </div>
        <button id="close-inspector" class="btn btn-icon" title="Fechar detalhes">✕</button>
      </div>

      <div class="inspector-body">
        <div class="meta-block">
          <div class="summary-row">
            <span class="summary-label">Caminho</span>
            <button id="open-folder-btn" class="btn btn-sm" data-path="${escapeHtml(
              app.install_path
            )}">Abrir Pasta</button>
          </div>
          <div class="meta-path">${escapeHtml(app.install_path)}</div>
          <div class="summary-row" style="margin-top:4px">
            <span class="summary-label">App: <strong>${formatBytes(
              app.app_size_bytes
            )}</strong></span>
            <span class="summary-label">Cache: <strong>${formatBytes(
              app.cache_size_bytes
            )}</strong></span>
            <span class="summary-label">Dados: <strong>${formatBytes(
              app.config_size_bytes
            )}</strong></span>
          </div>
        </div>

        <div>
          <div class="section-head">
            <h3>Caches Identificados (${app.cache_entries.length})</h3>
          </div>
          ${
            app.cache_entries.length === 0
              ? `<p class="summary-label">Nenhum arquivo de cache detectado para este app.</p>`
              : `<div class="path-list">
                  ${app.cache_entries
                    .map(
                      (entry) => `
                    <label class="path-item">
                      <input type="checkbox" class="inspector-path-check" data-path="${escapeHtml(
                        entry.path
                      )}" ${state.checkedPaths.has(entry.path) ? "checked" : ""} />
                      <div class="path-item-body">
                        <div class="path-item-top">
                          <span>${escapeHtml(entry.description)}</span>
                          <span class="path-item-size">${formatBytes(
                            entry.size_bytes
                          )}</span>
                        </div>
                        <div class="path-item-raw">${escapeHtml(entry.path)}</div>
                      </div>
                    </label>
                  `
                    )
                    .join("")}
                </div>`
          }
        </div>

        ${
          app.config_entries.length > 0
            ? `
          <div>
            <div class="section-head">
              <h3>Configurações & Dados (${app.config_entries.length})</h3>
            </div>
            <div class="path-list">
              ${app.config_entries
                .map(
                  (entry) => `
                <label class="path-item">
                  <input type="checkbox" class="inspector-path-check" data-path="${escapeHtml(
                    entry.path
                  )}" ${state.checkedPaths.has(entry.path) ? "checked" : ""} />
                  <div class="path-item-body">
                    <div class="path-item-top">
                      <span>${escapeHtml(entry.description)}</span>
                      <span class="path-item-size">${formatBytes(
                        entry.size_bytes
                      )}</span>
                    </div>
                    <div class="path-item-raw">${escapeHtml(entry.path)}</div>
                  </div>
                </label>
              `
                )
                .join("")}
            </div>
          </div>
        `
            : ""
        }

        ${
          app.integration_entries.length > 0
            ? `
          <div>
            <div class="section-head">
              <h3>Integração Desktop</h3>
            </div>
            <div class="path-list">
              ${app.integration_entries
                .map(
                  (entry) => `
                <div class="path-item">
                  <div class="path-item-body">
                    <div class="path-item-top">
                      <span>${escapeHtml(entry.description)}</span>
                      <span class="path-item-size">${formatBytes(
                        entry.size_bytes
                      )}</span>
                    </div>
                    <div class="path-item-raw">${escapeHtml(entry.path)}</div>
                  </div>
                </div>
              `
                )
                .join("")}
            </div>
          </div>
        `
            : ""
        }
      </div>

      <div class="inspector-footer">
        <button
          id="inspector-clean-btn"
          class="btn btn-amber"
          ${totalSelectedPaths.length === 0 || state.busy ? "disabled" : ""}
        >
          Limpar Selecionados (${totalSelectedPaths.length})
        </button>
        <button
          id="inspector-delete-btn"
          class="btn btn-danger"
          ${state.busy ? "disabled" : ""}
        >
          ${app.uninstall_method === "CacheOnly" ? "Apagar Cache" : "Apagar App"}
        </button>
      </div>
    </aside>
  `;
}

function renderModal(): string {
  if (state.progress) {
    const p = state.progress;
    const width = p.indeterminate
      ? 42
      : Math.max(0, Math.min(100, p.percent));
    const title =
      p.phase === "clean"
        ? `Limpando ${p.app_name}`
        : `Removendo ${p.app_name}`;
    const stepText =
      p.total > 0
        ? `${Math.min(p.current + (p.phase === "done" ? 0 : 1), p.total)}/${p.total}`
        : "";
    return `
      <div class="modal-backdrop" id="progress-backdrop">
        <div class="modal progress-modal" role="status" aria-live="polite">
          <div class="progress-header">
            <h3 id="progress-title">${escapeHtml(title)}</h3>
            <span class="progress-percent" id="progress-percent">${
              p.indeterminate ? "..." : `${p.percent}%`
            }</span>
          </div>
          <div class="progress-track">
            <div
              class="progress-fill ${p.indeterminate ? "indeterminate" : ""}"
              id="progress-fill"
              style="width: ${width}%"
            ></div>
          </div>
          <div class="progress-meta">
            <span id="progress-message">${escapeHtml(p.message)}</span>
            <span class="progress-step" id="progress-step">${stepText}</span>
          </div>
        </div>
      </div>
    `;
  }

  if (state.confirmBulkCache && state.summary) {
    const allCachePaths = state.summary.apps.flatMap((a) =>
      a.cache_entries.map((c) => c.path)
    );
    return `
      <div class="modal-backdrop" id="modal-backdrop">
        <div class="modal">
          <h3>Limpar todo o cache detectado?</h3>
          <p>
            Isso removerá <strong>${allCachePaths.length}</strong> pasta(s) de cache
            totalizando <strong>${formatBytes(
              state.summary.total_cache_bytes
            )}</strong> (incluindo caches de AppImages, Electron/WebView e caches órfãos).
            Suas configurações pessoais serão mantidas.
          </p>
          <div class="modal-actions">
            <button id="modal-cancel" class="btn">Cancelar</button>
            <button id="modal-confirm-bulk" class="btn btn-amber">Limpar Tudo</button>
          </div>
        </div>
      </div>
    `;
  }

  if (state.confirmApp) {
    const app = state.confirmApp;
    return `
      <div class="modal-backdrop" id="modal-backdrop">
        <div class="modal">
          <h3>${
            app.uninstall_method === "CacheOnly"
              ? `Apagar "${escapeHtml(app.name)}"?`
              : `Remover "${escapeHtml(app.name)}"?`
          }</h3>
          <p>
            ${
              app.uninstall_command
                ? `Será executado o comando de desinstalação do sistema:`
                : state.moveToTrash
                ? `O arquivo/pasta abaixo será movido para a Lixeira:`
                : `O arquivo/pasta abaixo será apagado permanentemente:`
            }
          </p>
          <div class="modal-code">${escapeHtml(
            app.uninstall_command ?? app.install_path
          )}</div>

          ${
            app.cache_entries.length > 0 || app.integration_entries.length > 0
              ? `
            <label class="toggle-label">
              <input type="checkbox" id="modal-include-cache" ${
                state.includeCacheOnDelete ? "checked" : ""
              } />
              <span>Remover também caches e atalhos .desktop (${formatBytes(
                app.cache_size_bytes
              )})</span>
            </label>
          `
              : ""
          }

          ${
            app.config_entries.length > 0
              ? `
            <label class="toggle-label">
              <input type="checkbox" id="modal-include-config" ${
                state.includeConfigOnDelete ? "checked" : ""
              } />
              <span>Remover configurações e dados salvos (${formatBytes(
                app.config_size_bytes
              )})</span>
            </label>
          `
              : ""
          }

          <div class="modal-actions">
            <button id="modal-cancel" class="btn">Cancelar</button>
            <button id="modal-confirm-delete" class="btn btn-danger">Confirmar Remoção</button>
          </div>
        </div>
      </div>
    `;
  }

  return "";
}

function attachEvents() {
  document.getElementById("theme-toggle")?.addEventListener("click", () => {
    state.darkTheme = !state.darkTheme;
    render();
  });

  document.getElementById("rescan-btn")?.addEventListener("click", () => {
    void scanApps();
  });

  document
    .getElementById("clean-all-cache-btn")
    ?.addEventListener("click", () => {
      state.confirmBulkCache = true;
      render();
    });

  document.querySelectorAll<HTMLButtonElement>(".nav-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.filter = (btn.dataset.filter as CategoryFilter) ?? "all";
      render();
    });
  });

  const searchInput = document.getElementById(
    "search-input"
  ) as HTMLInputElement | null;
  searchInput?.addEventListener("input", (e) => {
    const target = e.target as HTMLInputElement;
    const pos = target.selectionStart;
    state.search = target.value;
    render();
    const nextInput = document.getElementById(
      "search-input"
    ) as HTMLInputElement | null;
    if (nextInput) {
      nextInput.focus();
      if (pos !== null) nextInput.setSelectionRange(pos, pos);
    }
  });

  document
    .getElementById("only-cache-toggle")
    ?.addEventListener("change", (e) => {
      state.onlyWithCache = (e.target as HTMLInputElement).checked;
      render();
    });

  document.getElementById("trash-toggle")?.addEventListener("change", (e) => {
    state.moveToTrash = (e.target as HTMLInputElement).checked;
  });

  document.getElementById("sort-select")?.addEventListener("change", (e) => {
    state.sort = (e.target as HTMLSelectElement).value as SortMode;
    render();
  });

  document
    .querySelectorAll<HTMLDivElement>(".app-row[data-app-id]")
    .forEach((row) => {
      row.addEventListener("click", () => {
        const id = row.dataset.appId;
        const app = state.summary?.apps.find((a) => a.id === id) ?? null;
        selectApp(app);
      });
    });

  document
    .querySelectorAll<HTMLButtonElement>(".row-clean-btn")
    .forEach((btn) => {
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        const id = btn.dataset.appId;
        const app = state.summary?.apps.find((a) => a.id === id);
        if (!app) return;
        const paths = app.cache_entries.map((c) => c.path);
        void clearCachePaths(paths, `Cache de "${app.name}"`);
      });
    });

  document
    .querySelectorAll<HTMLButtonElement>(".row-delete-btn")
    .forEach((btn) => {
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        const id = btn.dataset.appId;
        const app = state.summary?.apps.find((a) => a.id === id) ?? null;
        if (!app) return;
        state.confirmApp = app;
        state.includeCacheOnDelete = true;
        state.includeConfigOnDelete = false;
        render();
      });
    });

  document.getElementById("close-inspector")?.addEventListener("click", () => {
    selectApp(null);
  });

  document
    .getElementById("open-folder-btn")
    ?.addEventListener("click", (e) => {
      const p = (e.currentTarget as HTMLButtonElement).dataset.path;
      if (p) void openFolder(p);
    });

  document
    .querySelectorAll<HTMLInputElement>(".inspector-path-check")
    .forEach((chk) => {
      chk.addEventListener("change", () => {
        const p = chk.dataset.path;
        if (!p) return;
        if (chk.checked) state.checkedPaths.add(p);
        else state.checkedPaths.delete(p);
        render();
      });
    });

  document
    .getElementById("inspector-clean-btn")
    ?.addEventListener("click", () => {
      const app = state.summary?.apps.find((a) => a.id === state.selectedId);
      if (!app) return;
      const selected = Array.from(state.checkedPaths);
      void clearCachePaths(selected, `Itens de "${app.name}"`);
    });

  document
    .getElementById("inspector-delete-btn")
    ?.addEventListener("click", () => {
      const app = state.summary?.apps.find((a) => a.id === state.selectedId);
      if (!app) return;
      state.confirmApp = app;
      state.includeCacheOnDelete = true;
      state.includeConfigOnDelete = false;
      render();
    });

  document.getElementById("modal-cancel")?.addEventListener("click", () => {
    state.confirmApp = null;
    state.confirmBulkCache = false;
    render();
  });

  document
    .getElementById("modal-include-cache")
    ?.addEventListener("change", (e) => {
      state.includeCacheOnDelete = (e.target as HTMLInputElement).checked;
    });

  document
    .getElementById("modal-include-config")
    ?.addEventListener("change", (e) => {
      state.includeConfigOnDelete = (e.target as HTMLInputElement).checked;
    });

  document
    .getElementById("modal-confirm-delete")
    ?.addEventListener("click", () => {
      void confirmDeleteApp();
    });

  document
    .getElementById("modal-confirm-bulk")
    ?.addEventListener("click", () => {
      const allPaths =
        state.summary?.apps.flatMap((a) => a.cache_entries.map((c) => c.path)) ??
        [];
      state.confirmBulkCache = false;
      void clearCachePaths(allPaths, "Limpeza global de cache");
    });
}

void setupProgressListener();
void scanApps();
