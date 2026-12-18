<script setup lang="ts">
import { TrashIcon, UploadIcon } from '@modrinth/assets'
import { Avatar, Button, defineMessages, injectNotificationManager, useVIntl } from '@modrinth/ui'
import { useMutation, useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, ref, watch } from 'vue'

import {
	getAppLibErrorCode,
	LOCAL_SERVER_ERROR_CODES,
	SERVER_ICON_EXTENSIONS,
} from '@/features/local-servers/local-server'
import { localServerIconQueryOptions, localServerKeys } from '@/features/local-servers/queries'
import { toError } from '@/helpers/errors'
import {
	removeLocalServerIcon,
	setLocalServerIcon,
} from '@/platform/app-lib/local-servers/commands'
import { pickImageFile } from '@/platform/dialogs'

const props = defineProps<{ instanceId: string }>()

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const queryClient = useQueryClient()

const messages = defineMessages({
	heading: {
		id: 'instance.settings.tabs.server-properties.icon',
		defaultMessage: 'Server icon',
	},
	description: {
		id: 'instance.settings.tabs.server-properties.icon.description',
		defaultMessage:
			'Shown next to the server in the multiplayer server list. Images are resized to 64×64. A running server shows a new icon after a restart.',
	},
	alt: {
		id: 'instance.settings.tabs.server-properties.icon.alt',
		defaultMessage: 'Server icon',
	},
	upload: {
		id: 'instance.settings.tabs.server-properties.icon.upload',
		defaultMessage: 'Upload icon',
	},
	remove: {
		id: 'instance.settings.tabs.server-properties.icon.remove',
		defaultMessage: 'Remove icon',
	},
	imageFilter: {
		id: 'instance.settings.tabs.server-properties.icon.image-filter',
		defaultMessage: 'Image',
	},
	invalidImage: {
		id: 'instance.settings.tabs.server-properties.icon.invalid-image',
		defaultMessage:
			'This file could not be read as an image. Choose a PNG, JPEG, WebP, GIF or ICO file.',
	},
})

const iconQuery = useQuery(
	computed(() => ({
		...localServerIconQueryOptions(props.instanceId),
		enabled: !!props.instanceId,
	})),
)

const iconError = ref<string | null>(null)

watch(iconQuery.error, (error) => {
	if (error) handleError(toError(error))
})

function showError(error: unknown) {
	if (getAppLibErrorCode(error) === LOCAL_SERVER_ERROR_CODES.invalidImage) {
		iconError.value = formatMessage(messages.invalidImage)
	} else {
		handleError(toError(error))
	}
}

const setMutation = useMutation({
	mutationFn: ({ instanceId, path }: { instanceId: string; path: string }) =>
		setLocalServerIcon(instanceId, path),
	onMutate: () => {
		iconError.value = null
	},
	onSuccess: (dataUrl, { instanceId }) => {
		queryClient.setQueryData(localServerKeys.icon(instanceId), dataUrl)
	},
	onError: showError,
})

const removeMutation = useMutation({
	mutationFn: (instanceId: string) => removeLocalServerIcon(instanceId),
	onMutate: () => {
		iconError.value = null
	},
	onSuccess: (_result, instanceId) => {
		queryClient.setQueryData(localServerKeys.icon(instanceId), null)
	},
	onError: showError,
})

const busy = computed(() => setMutation.isPending.value || removeMutation.isPending.value)

async function upload() {
	const instanceId = props.instanceId
	const path = await pickImageFile(
		formatMessage(messages.imageFilter),
		SERVER_ICON_EXTENSIONS,
	).catch((error: unknown) => {
		handleError(toError(error))
		return null
	})
	if (path) setMutation.mutate({ instanceId, path })
}
</script>

<template>
	<section class="flex flex-col gap-2.5">
		<h3 class="m-0 text-base font-semibold text-contrast">{{ formatMessage(messages.heading) }}</h3>
		<div class="flex items-center gap-4">
			<Avatar
				:src="iconQuery.data.value ?? null"
				:alt="formatMessage(messages.alt)"
				size="64px"
				no-shadow
			/>
			<div class="flex flex-wrap gap-2">
				<Button :disabled="busy" :loading="setMutation.isPending.value" @click="upload">
					<UploadIcon />
					{{ formatMessage(messages.upload) }}
				</Button>
				<Button
					v-if="iconQuery.data.value"
					:disabled="busy"
					:loading="removeMutation.isPending.value"
					@click="removeMutation.mutate(instanceId)"
				>
					<TrashIcon />
					{{ formatMessage(messages.remove) }}
				</Button>
			</div>
		</div>
		<p class="m-0">{{ formatMessage(messages.description) }}</p>
		<p v-if="iconError" class="m-0 text-red">{{ iconError }}</p>
	</section>
</template>
