import { createContext } from '@modrinth/ui'
import type { ComputedRef, Ref } from 'vue'

import type { GameInstance } from '@/helpers/types'

/** Stable ids of the instance settings tabs, used to open the modal on a specific tab. */
export type InstanceSettingsTabId =
	| 'general'
	| 'installation'
	| 'server-properties'
	| 'players'
	| 'sharing'
	| 'troubleshooting'
	| 'sandbox'
	| 'java'
	| 'window'
	| 'hooks'
	| 'syncing'

export interface InstanceSettingsContext {
	instance: ComputedRef<GameInstance>
	offline?: boolean
	isMinecraftServer: Ref<boolean>
	onUnlinked: () => void
	closeModal?: (onAfterClose?: () => void) => void
}

export const [injectInstanceSettings, provideInstanceSettings] =
	createContext<InstanceSettingsContext>('InstanceSettingsModal', 'instanceSettings')
