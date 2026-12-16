import type { IconConfig } from '@modrinth/api-client'

import type { DisabledClientOnlyContent } from '@/generated/app-events/DisabledClientOnlyContent'
import type { LocalServerState } from '@/generated/app-events/LocalServerState'
import type { LocalServerStatus } from '@/generated/app-events/LocalServerStatus'
import type { InstallJobSnapshot } from '@/helpers/install'

export type { DisabledClientOnlyContent, LocalServerState, LocalServerStatus }

/** Loaders the local-server backend can install and launch. */
export type LocalServerLoader = 'vanilla' | 'fabric' | 'forge' | 'neoforge'

/** Argument of `local_server_create`. A `null` loader version picks the recommended one. */
export interface LocalServerCreateRequest {
	name: string
	gameVersion: string
	loader: LocalServerLoader
	loaderVersion?: string | null
	iconPath?: string | null
	iconConfig?: IconConfig | null
}

/** One `key=value` entry of `server.properties`. */
export interface ServerProperty {
	key: string
	value: string
}

export interface ServerProperties {
	/** Whether `server.properties` exists. When it does not, `properties` holds Minecraft's defaults. */
	exists: boolean
	properties: ServerProperty[]
}

export interface ServerPropertiesWrite {
	properties: ServerProperty[]
	/** The server is running and only picks up the change after a restart. */
	restart_required: boolean
}

/** Result of `local_server_duplicate_from_instance`. */
export interface LocalServerDuplicate {
	job: InstallJobSnapshot
	/** Content paths of the source instance that are copied to the server. */
	included_content: string[]
	/** Mods copied disabled because their project does not support servers. */
	disabled_client_only: DisabledClientOnlyContent[]
	/** Copied content whose server support could not be verified. It stays enabled. */
	unknown_metadata: string[]
	/** Resource packs and shaders of the source instance, which are not copied. */
	skipped_content: string[]
	/** Folders copied as they are. */
	copied_folders: string[]
	/** Kinds of client data that are never copied. */
	skipped_categories: string[]
}
