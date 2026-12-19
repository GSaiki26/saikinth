import { open, save, type SaveDialogOptions } from '@tauri-apps/plugin-dialog'

export async function pickDirectory(title: string): Promise<string | null> {
	const directory = await open({ multiple: false, directory: true, title })
	return typeof directory === 'string' ? directory : null
}

export function pickFile(): Promise<string | null> {
	return open({ multiple: false, directory: false })
}

/** Picks one image file with the given extensions. `name` labels the filter in the dialog. */
export async function pickImageFile(
	name: string,
	extensions: readonly string[],
): Promise<string | null> {
	const path = await open({ multiple: false, filters: [{ name, extensions: [...extensions] }] })
	return typeof path === 'string' ? path : null
}

/** Picks one Modrinth modpack (`.mrpack`) file. `name` labels the filter in the dialog. */
export async function pickModpackFile(name: string): Promise<string | null> {
	const path = await open({ multiple: false, filters: [{ name, extensions: ['mrpack'] }] })
	return typeof path === 'string' ? path : null
}

/** Asks where to save a Modrinth modpack (`.mrpack`) file. `name` labels the filter. */
export async function pickModpackSavePath(
	defaultFileName: string,
	name: string,
): Promise<string | null> {
	const path = await save({
		defaultPath: defaultFileName,
		filters: [{ name, extensions: ['mrpack'] }],
	})
	return path ?? null
}

export async function pickFiles(): Promise<string[]> {
	const files = await open({ multiple: true })
	return files ?? []
}

export function pickSaveFile(options: SaveDialogOptions): Promise<string | null> {
	return save(options)
}
