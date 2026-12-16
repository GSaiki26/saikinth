<script setup lang="ts">
import { ServerIcon, SpinnerIcon, XIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	defineMessages,
	injectNotificationManager,
	Input,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { computed, ref } from 'vue'

import { toError } from '@/helpers/errors'
import type { GameInstance } from '@/helpers/types'
import { duplicateInstanceAsLocalServer } from '@/platform/app-lib/local-servers/commands'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()

const messages = defineMessages({
	header: {
		id: 'app.local-server.duplicate-modal.header',
		defaultMessage: 'Duplicate as server',
	},
	description: {
		id: 'app.local-server.duplicate-modal.description',
		defaultMessage:
			'Creates a local server with the game version, loader, mods, data packs and config of this instance. Mods that only work on the client are copied disabled.',
	},
	nameLabel: {
		id: 'app.local-server.duplicate-modal.name.label',
		defaultMessage: 'Name',
	},
	defaultName: {
		id: 'app.local-server.duplicate-modal.name.default',
		defaultMessage: '{name} server',
	},
	duplicateButton: {
		id: 'app.local-server.duplicate-modal.duplicate',
		defaultMessage: 'Create server',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const sourceInstance = ref<GameInstance | null>(null)
const name = ref('')
const submitting = ref(false)

const defaultName = computed(() =>
	sourceInstance.value
		? formatMessage(messages.defaultName, { name: sourceInstance.value.name })
		: '',
)

function reset() {
	sourceInstance.value = null
	name.value = ''
	submitting.value = false
}

function show(instance: GameInstance) {
	sourceInstance.value = instance
	name.value = formatMessage(messages.defaultName, { name: instance.name })
	modal.value?.show()
}

function hide() {
	modal.value?.hide()
}

async function duplicate() {
	const instance = sourceInstance.value
	if (!instance || submitting.value) return

	submitting.value = true
	try {
		await duplicateInstanceAsLocalServer(instance.id, name.value.trim() || defaultName.value)
		hide()
	} catch (error) {
		handleError(toError(error))
	} finally {
		submitting.value = false
	}
}

defineExpose({ show, hide })
</script>

<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header)"
		width="32rem"
		max-width="32rem"
		:on-hide="reset"
	>
		<div class="flex flex-col gap-4">
			<p class="m-0 leading-normal text-secondary">{{ formatMessage(messages.description) }}</p>
			<div class="flex flex-col gap-2">
				<span class="font-semibold text-contrast">{{ formatMessage(messages.nameLabel) }}</span>
				<Input v-model="name" :placeholder="defaultName" :maxlength="80" autocomplete="off" />
			</div>
		</div>

		<template #actions>
			<div class="flex justify-end gap-2">
				<Button type="outlined" :disabled="submitting" @click="hide">
					<XIcon />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button type="colored" color="brand" :disabled="submitting" @click="duplicate">
					<SpinnerIcon v-if="submitting" class="animate-spin" />
					<ServerIcon v-else />
					{{ formatMessage(messages.duplicateButton) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>
