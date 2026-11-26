# Apps Manager

Ferramenta desktop leve construída com **Tauri v2** + **Rust** + **TypeScript** para listar aplicativos, identificar caches (incluindo **AppImage**, **DEB**, **Flatpak**, **Snap**, **EXE** e **DMG**), limpar cache com segurança e desinstalar ou apagar aplicativos.

## O que ele identifica

- **AppImage**: arquivos `.AppImage` em `~/Applications`, `~/.local/bin`, `~/bin`, `~/Downloads`, `~/Desktop`, `/opt` e atalhos `.desktop`, além de:
  - Caches em `~/.cache/<app>`
  - Caches internos Electron/Chromium/Tauri em `~/.config/<app>/{Cache,GPUCache,Code Cache,ShaderCache,EBWebView,...}`
  - Montagens/diretórios temporários `/tmp/.mount_*`
  - Caches globais `appimagekit` e `AppImageLauncher`
  - Atalhos `appimagekit-*.desktop` em `~/.local/share/applications`
- **DEB / Sistema (Linux)**: pacotes `.deb` com entrada desktop via `dpkg-query` + caches associados e instaladores `.deb` em `~/Downloads`.
- **Flatpak & Snap**: apps instalados e seus diretórios de cache (`~/.var/app/*/cache` e `~/snap/*/{common,current}/.cache`).
- **Windows (`.exe` / `.msi`)**: programas via Registro (`Uninstall`), executáveis em `Downloads`/`Desktop` e caches em `%LOCALAPPDATA%`, `%APPDATA%`, `EBWebView`, `SquirrelTemp` e `%TEMP%`.
- **macOS (`.dmg` / `.app`)**: bundles em `/Applications` e `~/Applications`, imagens `.dmg` em `Downloads` e caches em `~/Library/Caches`, `Application Support`, `Logs`, `WebKit` e `Saved Application State`.
- **Caches Órfãos**: pastas de cache remanescentes de apps já removidos.

## Build por formato

```bash
npm install

# Linux (.AppImage e .deb)
npm run tauri build -- --bundles appimage,deb

# Windows (.exe via NSIS)
npm run tauri build -- --bundles nsis

# macOS (.dmg)
npm run tauri build -- --bundles dmg
```

O workflow em [`.github/workflows/build.yml`](.github/workflows/build.yml) gera automaticamente os pacotes **AppImage**, **DEB**, **EXE** e **DMG** no GitHub Actions.
