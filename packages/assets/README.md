# `@modrinth/assets`

This package contains various assets used across the Modrinth platform and Saikinth, including icons, images, and the Saikinth logo (`branding/saikinth/`). The Modrinth branding assets were removed from this fork.

<!-- prettier-ignore-start -->
<!-- ai-disclaimer:start -->
> **AI disclaimer** — This repository used AI for:
> - Local Minecraft server instances (e.g. vanilla/Fabric/Forge/NeoForge server installation, process control and console, server.properties editing, duplicate-as-server and server-side modpack installs, Servers tab UI)
> - Fork rebranding (e.g. Modrinth branding removal, Saikinth app identity)
> - Unit tests
> - Writing documentation
<!-- ai-disclaimer:end -->
<!-- prettier-ignore-end -->

Modrinth uses the [Lucide icon set](https://lucide.dev/) for its icons, which are automatically imported and exported in the `index.ts` file. This file is generated through the `pnpm run fix` command, which also ensures that all icons are consistent and correctly formatted.

## Adding New Assets

If you're adding a new icon from the [Lucide icon set](https://lucide.dev/), download the icon as an SVG file and place it in the `icons` directory. The icon should be named in kebab-case (e.g., `example-icon.svg`). Then run the `pnpm run fix` command to automatically generate the necessary imports and exports.

If you're adding anything else, you should manually add the import statement to `index.ts` and ensure it is exported correctly.
