import type { Labrinth } from '@modrinth/api-client'
import { createContext } from '@modrinth/ui'
import type { ComputedRef, Ref } from 'vue'

import type { InstanceSettingsTabId } from '@/features/instances/settings-modal/instance-settings-context'
import type { GameInstance } from '@/helpers/types'
import type { LocalServerState } from '@/platform/app-lib/local-servers/types'
import type { ServerStatus } from '@/platform/app-lib/worlds/types'

export interface InstancePageContext {
	readonly instanceId: ComputedRef<string>
	readonly instance: ComputedRef<GameInstance>
	readonly linkedProject: ComputedRef<Labrinth.Projects.v3.Project | undefined>
	/** A client instance linked to a remote server (Modrinth Hosting or a server project). */
	readonly isServerInstance: ComputedRef<boolean>
	/** An instance that runs a Minecraft server on this computer. */
	readonly isLocalServer: ComputedRef<boolean>
	readonly localServerState: ComputedRef<LocalServerState>
	readonly serverAddress: ComputedRef<string | null | undefined>
	readonly serverStatus: ComputedRef<ServerStatus | undefined>
	readonly serverStatusLoading: ComputedRef<boolean>
	readonly sharedInstanceUpdateAvailable: ComputedRef<boolean>
	readonly offline: Readonly<Ref<boolean>>
	readonly playing: ComputedRef<boolean>
	readonly loading: Readonly<Ref<boolean>>
	readonly stopping: Readonly<Ref<boolean>>
	refreshInstance: () => Promise<void>
	refreshPlayState: () => Promise<void>
	refreshServerStatus: () => Promise<void>
	play: () => Promise<void>
	stop: () => Promise<void>
	kill: () => Promise<void>
	playServer: () => Promise<void>
	openSettings: (tab?: InstanceSettingsTabId) => void
	browseContent: (projectType?: string) => Promise<void>
	browseServers: () => Promise<void>
	reviewSharedInstanceUpdate: (event?: MouseEvent) => void
}

export const [injectInstancePage, provideInstancePage] =
	createContext<InstancePageContext>('InstancePage')
