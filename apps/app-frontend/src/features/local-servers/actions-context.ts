import { type AbstractWebNotificationManager, createContext } from '@modrinth/ui'
import { useQueryClient } from '@tanstack/vue-query'
import { reactive, useTemplateRef } from 'vue'

import { useAppEvent } from '@/composables/use-app-event'
import { handleSevereError } from '@/composables/use-error.js'
import { toError } from '@/helpers/errors'
import type { GameInstance } from '@/helpers/types'
import {
	acceptLocalServerEula,
	getLocalServerEulaAccepted,
	killLocalServer,
	startLocalServer,
	stopLocalServer,
} from '@/platform/app-lib/local-servers/commands'
import type { LocalServerStatus } from '@/platform/app-lib/local-servers/types'
import type { AppEvents } from '@/providers/app-events'

import { getAppLibErrorCode, LOCAL_SERVER_ERROR_CODES } from './local-server'
import type LocalServerModals from './local-server-modals.vue'
import { localServerKeys } from './queries'

/** Local-server actions shared app-wide. Provided once at the root by the setup below. */
export interface LocalServerActionsContext {
	/** Opens the creation flow. */
	create: () => void
	/** Starts the server, asking for the Minecraft EULA first when it was not accepted yet. */
	start: (instanceId: string) => Promise<void>
	/** Stops gracefully. Errors other than "not running" are shown as a toast. */
	stop: (instanceId: string) => Promise<void>
	kill: (instanceId: string) => Promise<void>
	/** Stops, then starts only when the stop succeeded. */
	restart: (instanceId: string) => Promise<void>
	/** True from the start request until it resolves, including while the EULA prompt is open. */
	isStarting: (instanceId: string) => boolean
	/** Asks for a name, then copies the client instance into a new local server. */
	duplicateAsServer: (instance: GameInstance) => void
}

export const [injectLocalServerActions, provideLocalServerActions] =
	createContext<LocalServerActionsContext>('LocalServerModals', 'localServerActions')

/**
 * Provides {@link LocalServerActionsContext} and keeps every status query in sync with
 * `local_server` app events. Call once from the root setup; it needs `<LocalServerModals
 * ref="localServerModals" />` rendered in the same component.
 */
export function setupLocalServerActionsProvider(
	notificationManager: AbstractWebNotificationManager,
	appEvents: AppEvents,
) {
	const { handleError } = notificationManager
	const queryClient = useQueryClient()
	const modals = useTemplateRef<InstanceType<typeof LocalServerModals>>('localServerModals')
	const starting = reactive(new Set<string>())
	const eventRevisions = new Map<string, number>()

	function setStatus(status: LocalServerStatus) {
		queryClient.setQueryData(localServerKeys.status(status.instance_id), status)
	}

	useAppEvent(
		'local_server',
		(status) => {
			eventRevisions.set(status.instance_id, (eventRevisions.get(status.instance_id) ?? 0) + 1)
			setStatus(status)
		},
		appEvents,
	)

	/**
	 * Runs a status-returning command and applies its snapshot only when no `local_server` event
	 * arrived meanwhile, so a stale response never overwrites newer event-driven state.
	 */
	async function runStatusCommand(
		instanceId: string,
		command: (instanceId: string) => Promise<LocalServerStatus>,
	) {
		const revision = eventRevisions.get(instanceId) ?? 0
		const status = await command(instanceId)
		if ((eventRevisions.get(instanceId) ?? 0) === revision) setStatus(status)
	}

	async function acceptEula(instanceId: string) {
		if (!(await modals.value?.confirmEula())) return false
		try {
			await acceptLocalServerEula(instanceId)
			return true
		} catch (error) {
			handleError(toError(error))
			return false
		}
	}

	async function start(instanceId: string) {
		if (starting.has(instanceId)) return
		starting.add(instanceId)
		try {
			if (!(await getLocalServerEulaAccepted(instanceId)) && !(await acceptEula(instanceId))) {
				return
			}
			await runStatusCommand(instanceId, startLocalServer)
		} catch (error) {
			if (getAppLibErrorCode(error) === LOCAL_SERVER_ERROR_CODES.eulaNotAccepted) {
				if (await acceptEula(instanceId)) {
					await runStatusCommand(instanceId, startLocalServer).catch((retryError) =>
						handleSevereError(retryError, { instanceId }),
					)
				}
				return
			}
			handleSevereError(error, { instanceId })
		} finally {
			starting.delete(instanceId)
		}
	}

	/** Returns whether the server is stopped afterwards; other failures are surfaced to the user. */
	async function runStopCommand(
		instanceId: string,
		command: (instanceId: string) => Promise<LocalServerStatus>,
	): Promise<boolean> {
		try {
			await runStatusCommand(instanceId, command)
			return true
		} catch (error) {
			if (getAppLibErrorCode(error) === LOCAL_SERVER_ERROR_CODES.notRunning) {
				await queryClient.invalidateQueries({ queryKey: localServerKeys.status(instanceId) })
				return true
			}
			handleError(toError(error))
			return false
		}
	}

	async function restart(instanceId: string) {
		if (await runStopCommand(instanceId, stopLocalServer)) await start(instanceId)
	}

	provideLocalServerActions({
		create: () => modals.value?.showCreate(),
		start,
		stop: async (instanceId) => {
			await runStopCommand(instanceId, stopLocalServer)
		},
		kill: async (instanceId) => {
			await runStopCommand(instanceId, killLocalServer)
		},
		restart,
		isStarting: (instanceId) => starting.has(instanceId),
		duplicateAsServer: (instance) => modals.value?.duplicateAsServer(instance),
	})
}
