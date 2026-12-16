import { injectNotificationManager } from '@modrinth/ui'
import { computed, type MaybeRefOrGetter, onMounted, ref, toValue } from 'vue'
import { useRouter } from 'vue-router'

import { useAppEvent } from '@/composables/use-app-event'
import { handleSevereError } from '@/composables/use-error.js'
import { injectLocalServerActions } from '@/features/local-servers/actions-context'
import { isLocalServer } from '@/features/local-servers/local-server'
import { useLocalServerStatus } from '@/features/local-servers/use-local-server-status'
import { kill, run } from '@/helpers/instance'
import { get_by_instance_id } from '@/helpers/process'
import type { GameInstance } from '@/helpers/types'
import { showInstanceInFolder } from '@/helpers/utils.js'

type ProcessEvent = 'installing' | 'launched' | 'finished'

export type InstanceCard = {
	instance: GameInstance
	playing: boolean
	play: (event: MouseEvent | null) => Promise<void>
	stop: (event: MouseEvent | null) => Promise<void>
	seeInstance: () => Promise<void>
	openFolder: () => Promise<void>
}

/**
 * Play, stop and navigation actions of an instance card. For a local server, play and stop start
 * and stop the server process instead of launching the game.
 */
export function useInstanceActions(
	instanceSource: MaybeRefOrGetter<GameInstance>,
	options: { beforeNavigate?: () => boolean } = {},
) {
	const { handleError } = injectNotificationManager()
	const router = useRouter()
	const localServerActions = injectLocalServerActions()
	const instance = computed(() => toValue(instanceSource))
	const localServer = computed(() => isLocalServer(instance.value))
	const localServerStatus = useLocalServerStatus(() => instance.value.id, localServer)

	const processPlaying = ref(false)
	const loading = ref(false)
	const currentEvent = ref<ProcessEvent | null>(null)
	const playing = computed(() =>
		localServer.value ? localServerStatus.active.value : processPlaying.value,
	)
	const modLoading = computed(() =>
		localServer.value
			? localServerActions.isStarting(instance.value.id)
			: loading.value ||
				currentEvent.value === 'installing' ||
				(currentEvent.value === 'launched' && !playing.value),
	)
	const installing = computed(() => instance.value.install_stage.includes('installing'))

	const navigate = async (to: Parameters<typeof router.push>[0]) => {
		if (options.beforeNavigate && !options.beforeNavigate()) return
		await router.push(to)
	}

	const checkProcess = async () => {
		if (localServer.value) {
			await localServerStatus.query.refetch()
			return
		}
		const runningProcesses = (await get_by_instance_id(instance.value.id).catch(handleError)) ?? []
		processPlaying.value = runningProcesses.length > 0
	}

	const play = async (event: MouseEvent | null) => {
		event?.stopPropagation()
		if (instance.value.launch_blocked || installing.value || modLoading.value) return
		if (localServer.value) {
			await localServerActions.start(instance.value.id)
			return
		}
		loading.value = true
		await run(instance.value.id).catch((err) =>
			handleSevereError(err, { instanceId: instance.value.id }),
		)
		loading.value = false
	}

	const stop = async (event: MouseEvent | null) => {
		event?.stopPropagation()
		if (localServer.value) {
			await localServerActions.stop(instance.value.id)
			return
		}
		processPlaying.value = false

		await kill(instance.value.id).catch(handleError)
	}

	const seeInstance = async () => {
		if (installing.value) return
		await navigate(`/instance/${encodeURIComponent(instance.value.id)}`)
	}

	const openFolder = async () => {
		await showInstanceInFolder(instance.value.id)
	}

	useAppEvent('process', (event) => {
		if (event.instance_id === instance.value.id) {
			currentEvent.value = event.event
			processPlaying.value = event.event === 'launched'
		}
	})

	onMounted(() => {
		if (!localServer.value) void checkProcess()
	})

	const card = computed<InstanceCard>(() => ({
		instance: instance.value,
		playing: playing.value,
		play,
		stop,
		seeInstance,
		openFolder,
	}))

	return {
		playing,
		loading,
		modLoading,
		installing,
		checkProcess,
		play,
		stop,
		seeInstance,
		openFolder,
		card,
	}
}
