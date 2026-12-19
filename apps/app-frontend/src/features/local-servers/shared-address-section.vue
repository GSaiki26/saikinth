<script setup lang="ts">
import { UploadIcon } from '@modrinth/assets'
import {
	Admonition,
	Button,
	commonMessages,
	defineMessages,
	injectNotificationManager,
	Input,
	useVIntl,
} from '@modrinth/ui'
import { useMutation, useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, ref, watch } from 'vue'

import { reconcileSharedInstancePublishState } from '@/features/instances/shared-instance-publish-state'
import { toError } from '@/helpers/errors'
import type { GameInstance } from '@/helpers/types'
import { setLocalServerSharedAddress } from '@/platform/app-lib/local-servers/commands'

import { getAppLibErrorCode, LOCAL_SERVER_ERROR_CODES } from './local-server'
import { localServerKeys, localServerSharedAddressQueryOptions } from './queries'

/** Longest address the backend accepts: the longest DNS name plus a port. */
const MAX_ADDRESS_LENGTH = 259

const props = defineProps<{
	instance: GameInstance
	publishDisabled: boolean
	publishPending: boolean
}>()

const emit = defineEmits<{
	publish: [event: MouseEvent]
}>()

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const queryClient = useQueryClient()

const messages = defineMessages({
	heading: {
		id: 'app.instance.share.server-address.heading',
		defaultMessage: 'Server address to share',
	},
	description: {
		id: 'app.instance.share.server-address.description',
		defaultMessage:
			'Friends you invite get this server in their server list. The address must be reachable from their network; setting up port forwarding or a tunnel is up to you.',
	},
	placeholder: {
		id: 'app.instance.share.server-address.placeholder',
		defaultMessage: 'play.example.com:25565',
	},
	invalidAddress: {
		id: 'app.instance.share.server-address.invalid',
		defaultMessage:
			'Enter a server address such as play.example.com or 203.0.113.5:25565. Ports go from 1 to 65535.',
	},
	addressRequired: {
		id: 'app.instance.share.server-address.required',
		defaultMessage: 'Set the address your friends join with before inviting them.',
	},
	publishReminderHeader: {
		id: 'app.instance.share.server-address.publish-reminder.header',
		defaultMessage: 'Push an update to share the new address',
	},
	publishReminderBody: {
		id: 'app.instance.share.server-address.publish-reminder.body-v2',
		defaultMessage:
			'Your friends get the new address with the next update you push. Keep servers.dat selected in its Files tab.',
	},
	pushUpdate: {
		id: 'app.instance.share.server-address.publish-reminder.push-button',
		defaultMessage: 'Push update',
	},
	clearHint: {
		id: 'app.instance.share.server-address.clear-hint',
		defaultMessage:
			"Saving an empty address empties your friends' server list with the next update you push.",
	},
})

const instanceId = computed(() => props.instance.id)
/** The server already has a shared instance, so a new address only reaches members on publish. */
const published = computed(() => props.instance.shared_instance?.role === 'owner')

const addressQuery = useQuery(
	computed(() => ({
		...localServerSharedAddressQueryOptions(instanceId.value),
		enabled: !!instanceId.value,
	})),
)

const input = ref<InstanceType<typeof Input>>()
const draft = ref('')
const loadedAddress = ref('')
const addressError = ref<string | null>(null)
const publishReminder = ref(false)

const savedAddress = computed(() => addressQuery.data.value ?? '')
const dirty = computed(() => draft.value.trim() !== savedAddress.value)
/** The owner is about to clear an address that members already received. */
const clearing = computed(() => published.value && !!savedAddress.value && !draft.value.trim())

watch(
	savedAddress,
	(address) => {
		if (draft.value === loadedAddress.value) draft.value = address
		loadedAddress.value = address
	},
	{ immediate: true },
)
watch(draft, () => {
	addressError.value = null
})
watch(addressQuery.error, (error) => {
	if (error) handleError(toError(error))
})
watch(instanceId, () => {
	publishReminder.value = false
	addressError.value = null
})

const saveMutation = useMutation({
	mutationFn: ({ id, address }: { id: string; address: string | null }) =>
		setLocalServerSharedAddress(id, address),
	onSuccess: (_result, { id, address }) => {
		queryClient.setQueryData(localServerKeys.sharedAddress(id), address)
		if (id !== instanceId.value || !published.value) return
		publishReminder.value = true
		void reconcileSharedInstancePublishState(props.instance)
	},
	onError: (error) => {
		if (getAppLibErrorCode(error) === LOCAL_SERVER_ERROR_CODES.invalidServerAddress) {
			addressError.value = formatMessage(messages.invalidAddress)
		} else {
			handleError(toError(error))
		}
	},
})

function save() {
	if (!dirty.value || saveMutation.isPending.value) return
	saveMutation.mutate({ id: instanceId.value, address: draft.value.trim() || null })
}

/** Shows that an address is needed before inviting and moves the focus to the field. */
function requireAddress() {
	addressError.value = formatMessage(messages.addressRequired)
	input.value?.focus()
}

/** Hides the reminder to push an update once a version with the address is published. */
function clearPublishReminder() {
	publishReminder.value = false
}

defineExpose({ requireAddress, clearPublishReminder })
</script>

<template>
	<section class="flex flex-col gap-2.5">
		<h3 class="m-0 text-base font-semibold text-contrast">{{ formatMessage(messages.heading) }}</h3>
		<p class="m-0">{{ formatMessage(messages.description) }}</p>
		<form class="flex flex-wrap items-center gap-2" @submit.prevent="save">
			<Input
				ref="input"
				v-model="draft"
				autocomplete="off"
				:maxlength="MAX_ADDRESS_LENGTH"
				:placeholder="formatMessage(messages.placeholder)"
				:spellcheck="false"
				:error="!!addressError"
				:disabled="addressQuery.isPending.value"
				wrapper-class="min-w-40 flex-1"
			/>
			<Button
				native-type="submit"
				:disabled="!dirty || saveMutation.isPending.value"
				:loading="saveMutation.isPending.value"
			>
				{{ formatMessage(commonMessages.saveButton) }}
			</Button>
		</form>
		<p v-if="addressError" class="m-0 text-red">{{ addressError }}</p>
		<p v-else-if="clearing" class="m-0 text-secondary">{{ formatMessage(messages.clearHint) }}</p>
		<Admonition
			v-if="publishReminder"
			type="info"
			inline-actions
			:header="formatMessage(messages.publishReminderHeader)"
		>
			{{ formatMessage(messages.publishReminderBody) }}
			<template #actions>
				<Button
					type="colored"
					color="blue"
					:disabled="publishDisabled"
					:loading="publishPending"
					@click="emit('publish', $event)"
				>
					<UploadIcon aria-hidden="true" />
					{{ formatMessage(messages.pushUpdate) }}
				</Button>
			</template>
		</Admonition>
	</section>
</template>
