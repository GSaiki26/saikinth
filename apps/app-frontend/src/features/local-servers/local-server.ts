import type { GameInstance } from '@/helpers/types'
import type { LocalServerLoader, LocalServerState } from '@/platform/app-lib/local-servers/types'

/** Loaders a local server can run. Quilt has no server launcher in the app. */
export const LOCAL_SERVER_LOADERS: readonly LocalServerLoader[] = [
	'vanilla',
	'fabric',
	'forge',
	'neoforge',
]

/** Shown in the EULA prompt before a server can start for the first time. */
export const MINECRAFT_EULA_URL = 'https://aka.ms/MinecraftEULA'

/** Backend error codes the frontend reacts to. Other codes surface their message as-is. */
export const LOCAL_SERVER_ERROR_CODES = {
	eulaNotAccepted: 'local_server_eula_not_accepted',
	notRunning: 'local_server_not_running',
	invalidServerProperty: 'invalid_server_property',
} as const

/**
 * Whether an instance is a local server rather than a client. Not the same as a "server instance",
 * which is a client instance linked to a remote server project.
 */
export function isLocalServer(instance: Pick<GameInstance, 'kind'> | null | undefined): boolean {
	return instance?.kind === 'local_server'
}

/** Narrows a loader name to one a local server can run. */
export function isLocalServerLoader(loader: string): loader is LocalServerLoader {
	return (LOCAL_SERVER_LOADERS as readonly string[]).includes(loader)
}

/** Whether the server process exists, including while it starts up or shuts down. */
export function isLocalServerActive(state: LocalServerState | null | undefined): boolean {
	return state === 'starting' || state === 'running' || state === 'stopping'
}

/** The `code` of an error returned by an app-lib command, when it has one. */
export function getAppLibErrorCode(error: unknown): string | null {
	if (error && typeof error === 'object' && 'code' in error) {
		const code = (error as { code: unknown }).code
		return typeof code === 'string' ? code : null
	}
	return null
}
