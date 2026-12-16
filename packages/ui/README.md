# @modrinth/ui

The shared Vue 3 component library used by both the [Modrinth Website](../../apps/frontend) and the [Saikinth app](../../apps/app-frontend). Components are platform-agnostic, with platform-specific behavior provided through dependency injection.

<!-- prettier-ignore-start -->
<!-- ai-disclaimer:start -->
> **AI disclaimer** — This repository used AI for:
> - Local Minecraft server instances (e.g. vanilla/Fabric/Forge/NeoForge server installation, process control and console, server.properties editing, duplicate-as-server and server-side modpack installs, Servers tab UI)
> - Fork rebranding (e.g. Modrinth branding removal, Saikinth app identity)
> - Unit tests
> - Writing documentation
<!-- ai-disclaimer:end -->
<!-- prettier-ignore-end -->

## Structure

```
src/
├── components/   # Vue components, grouped by feature
├── composables/  # Composition API hooks
├── layouts/      # Page layouts shared between the website and app
├── providers/    # Dependency injection contexts
├── utils/        # Utility functions and constants
├── locales/      # Translations
├── styles/       # Tailwind CSS utilities
└── stories/      # Storybook stories
```

Everything public is re-exported from [`index.ts`](./index.ts).

## Development

Browse and develop components in isolation with Storybook, from the repository root:

```bash
pnpm storybook
```

## License

Licensed under the GNU General Public License v3. Modrinth branding is excluded, see [COPYING.md](./COPYING.md) for details.
