# Saikinth

[Saikinth](https://github.com/GSaiki26/saikinth) is a fork of the [Modrinth monorepo](https://github.com/modrinth/code) and its desktop launcher, the Modrinth App. It adds local Minecraft servers: dedicated vanilla, Fabric, Forge and NeoForge servers that the app installs, runs and manages on your own machine. It also adds modpack layers: one instance can combine several modpacks, including local modpacks that you publish from your own instances and that other instances can follow for updates. Saikinth still uses the Modrinth platform for browsing and installing content, but it is not affiliated with or endorsed by Rinth, Inc.

> [!IMPORTANT]
> In-app updates are disabled until Saikinth has its own release channel.

<!-- prettier-ignore-start -->
<!-- ai-disclaimer:start -->
> **AI disclaimer** — This repository used AI for:
> - Local Minecraft server instances (e.g. vanilla/Fabric/Forge/NeoForge server installation, process control and console, server.properties editing, server icon and whitelist/operator/ban management, duplicate-as-server and server-side modpack installs, Servers tab UI)
> - Modpack layers (e.g. multiple modpacks per instance with version-conflict resolution, followable local modpacks with revisions, per-pack updates)
> - Fork rebranding (e.g. Modrinth branding removal, Saikinth app identity)
> - Unit tests
> - Writing documentation
<!-- ai-disclaimer:end -->
<!-- prettier-ignore-end -->

## Development

This repository contains several projects. Saikinth ships the desktop app; the website, API and documentation projects are inherited from the upstream monorepo.

| Project       | Directory           | Notes                                |
| ------------- | ------------------- | ------------------------------------ |
| App           | `apps/app`          | Tauri shell and Rust commands        |
| App frontend  | `apps/app-frontend` | Vue 3 frontend of the app            |
| Website       | `apps/frontend`     | Nuxt website (upstream, not shipped) |
| API           | `apps/labrinth`     | Rust API (upstream, not shipped)     |
| Documentation | `apps/docs`         | Astro documentation (upstream)       |

Shared libraries live in `packages/`.

### Pre-requisites

- [Node.js](https://nodejs.org/en/) 24.15 or newer
- [pnpm](https://pnpm.io/) (the version pinned in `package.json`, e.g. through Corepack)
- [Rust](https://www.rust-lang.org/tools/install) (the toolchain pinned in `rust-toolchain.toml`) and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for the app
- A JDK 17 (`packages/app-lib` builds its Java helpers with Gradle)

### Setup

```bash
pnpm install
pnpm app:dev
```

`pnpm app:dev` reads `packages/app-lib/.env`. `pnpm app:build` produces a release build of the app (see [Building the app](#building-the-app)).

Before opening a pull request, run the checks for the area you changed:

```bash
pnpm prepr:frontend:app
pnpm prepr:frontend:lib
pnpm prepr:frontend:web
```

### Building the app

Tauri builds the desktop app for the OS it runs on. The one exception is the Windows NSIS installer, which can be cross-compiled from Linux (see [Windows installer from Linux or WSL](#windows-installer-from-linux-or-wsl)). Only the Linux build has been compiled and tested in this fork. The Windows installer has been cross-compiled from WSL but not tested on Windows, and the macOS build is unverified.

On top of the pre-requisites above, install the system packages from the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS:

- **Windows:** Microsoft C++ Build Tools with "Desktop development with C++", the MSVC Rust toolchain, and WebView2 (already installed on Windows 10 1803 and later)
- **macOS:** Xcode Command Line Tools (`xcode-select --install`)
- **Linux (Debian/Ubuntu):** the WebKitGTK and related packages below, plus `libseccomp-dev` for the client sandbox ([details](apps/app/README.md#linux-libseccomp)). The Tauri page lists the packages for other distributions.

```bash
sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev libseccomp-dev
```

The build compiles the API URLs from `packages/app-lib/.env` into the binary, so create that file before building. Release builds use `.env.prod`. `.env.staging` and `.env.local` are also available:

```bash
cp packages/app-lib/.env.prod packages/app-lib/.env
```

The app doesn't read the file at runtime, so you have to rebuild after changing it. Leave `DATABASE_URL` commented out so that SQLx checks queries against the offline data in `packages/app-lib/.sqlx`. Set `SQLX_OFFLINE=true` to force this.

`pnpm app:build` builds every bundle type Tauri supports on the current OS (`bundle.targets` is `"all"`). Turborepo passes extra arguments to every `build` task it runs, not only to Tauri. To pick bundle types, call the Tauri CLI directly. It still builds the frontend first:

```bash
# Windows: NSIS installer (on Linux or WSL, see below)
pnpm --filter=@modrinth/app run tauri build --bundles nsis

# macOS: .app and .dmg
pnpm --filter=@modrinth/app run tauri build --bundles app,dmg

# Linux: AppImage, .deb and .rpm
pnpm --filter=@modrinth/app run tauri build --bundles appimage,deb,rpm
```

Bundles land in `target/release/bundle/<type>/` at the repository root (the Cargo workspace target directory). The file names follow Tauri's naming pattern, where `<version>` comes from `apps/app-frontend/package.json` (`1.0.0-local` unless you change it):

| OS      | Files                                                                                                                   |
| ------- | ----------------------------------------------------------------------------------------------------------------------- |
| Windows | `nsis/Saikinth_<version>_x64-setup.exe`                                                                                 |
| macOS   | `macos/Saikinth.app`, `dmg/Saikinth_<version>_<arch>.dmg`                                                               |
| Linux   | `appimage/Saikinth_<version>_amd64.AppImage`, `deb/Saikinth_<version>_amd64.deb`, `rpm/Saikinth-<version>-1.x86_64.rpm` |

Tauri can also build an MSI (`--bundles msi`), but its MSI bundler only accepts numeric pre-release versions and rejects `1.0.0-local`. For the same reason, a plain `pnpm app:build` on Windows can fail at the MSI step.

> [!WARNING]
>
> - Don't pass `--bundles updater` or `--features updater`. In-app updates are disabled and no updater channel is configured (`plugins.updater`), so the feature only adds dead code. The update signing keys will come with the GitHub Releases setup.
> - The builds are unsigned. No Windows `signCommand` or Apple signing identity/notarization is configured, so SmartScreen warns about the installer and Gatekeeper blocks the first launch on macOS.
> - The first build is slow. It needs network access for Gradle and for the bundler tools that Tauri downloads (such as NSIS and linuxdeploy).

#### Windows installer from Linux or WSL

Tauri can cross-compile the NSIS installer from Linux with [`cargo-xwin`](https://github.com/rust-cross/cargo-xwin), which downloads the MSVC CRT and Windows SDK. Other Windows bundle types, such as MSI, can't be built this way. Running `--bundles nsis` without the options below builds for Linux and produces no installer.

On top of the Linux pre-requisites above (including the JDK 17), install NSIS, the LLVM linker and tools, the Windows Rust target and `cargo-xwin`:

```bash
sudo apt install nsis lld llvm clang
rustup target add x86_64-pc-windows-msvc
cargo install --locked cargo-xwin
```

Then build with the `cargo-xwin` runner and the Windows target:

```bash
pnpm --filter=@modrinth/app run tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc --bundles nsis
```

The installer lands in `target/x86_64-pc-windows-msvc/release/bundle/nsis/Saikinth_<version>_x64-setup.exe`. The first build also downloads the Windows SDK into the `cargo-xwin` cache, so it needs network access. Later builds reuse the cache.

## Contributing and support

Report issues and send changes to [this repository](https://github.com/GSaiki26/saikinth). Saikinth is not supported by Modrinth, so please do not contact Modrinth support about it.

## License

All packages in this repository are licensed under their respective licenses. See the [copying guidelines](COPYING.md) for details. Modrinth branding assets have been removed from this fork as the copying guidelines require.
