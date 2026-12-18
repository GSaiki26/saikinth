<script setup lang="ts">
import { SpinnerIcon, TrashIcon, UnlinkIcon, XIcon } from '@modrinth/assets'
import {
	Button,
	commonMessages,
	defineMessages,
	injectNotificationManager,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { ref } from 'vue'

import { toError } from '@/helpers/errors'
import type { GameInstance } from '@/helpers/types'
import { removeModpackLayer } from '@/platform/app-lib/modpack-layers/commands'
import type { PackLayer } from '@/platform/app-lib/modpack-layers/types'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()

const messages = defineMessages({
	detachHeader: {
		id: 'app.modpack-layers.remove-modal.detach.header',
		defaultMessage: 'Detach {name}?',
	},
	removeHeader: {
		id: 'app.modpack-layers.remove-modal.remove.header',
		defaultMessage: 'Remove {name}?',
	},
	detachBody: {
		id: 'app.modpack-layers.remove-modal.detach.body',
		defaultMessage:
			'The modpack stops managing its files. They stay in the instance as your own content and are no longer updated with the modpack.',
	},
	removeBody: {
		id: 'app.modpack-layers.remove-modal.remove.body',
		defaultMessage:
			'The modpack and the files only it provides are deleted from the instance. Files another modpack also provides switch to that modpack’s version.',
	},
	detachAlternative: {
		id: 'app.modpack-layers.remove-modal.detach.alternative',
		defaultMessage: 'To delete its files as well, use Remove instead.',
	},
	removeAlternative: {
		id: 'app.modpack-layers.remove-modal.remove.alternative',
		defaultMessage: 'To keep its files, use Detach instead.',
	},
	detachButton: {
		id: 'app.modpack-layers.remove-modal.detach.button',
		defaultMessage: 'Detach',
	},
	removeButton: {
		id: 'app.modpack-layers.remove-modal.remove.button',
		defaultMessage: 'Remove',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
const instance = ref<GameInstance | null>(null)
const layer = ref<PackLayer | null>(null)
const keepFiles = ref(true)
const submitting = ref(false)

function reset() {
	instance.value = null
	layer.value = null
	submitting.value = false
}

/** Asks to detach (`keepFiles`) or remove a modpack layer from an instance. */
function show(target: GameInstance, targetLayer: PackLayer, keep: boolean) {
	instance.value = target
	layer.value = targetLayer
	keepFiles.value = keep
	modal.value?.show()
}

function hide() {
	modal.value?.hide()
}

async function confirm() {
	if (!instance.value || !layer.value || submitting.value) return

	submitting.value = true
	try {
		await removeModpackLayer(instance.value.id, layer.value.id, keepFiles.value)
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
		:header="
			formatMessage(keepFiles ? messages.detachHeader : messages.removeHeader, {
				name: layer?.name ?? '',
			})
		"
		width="32rem"
		max-width="32rem"
		:on-hide="reset"
	>
		<div class="flex flex-col gap-3">
			<p class="m-0 leading-normal text-primary">
				{{ formatMessage(keepFiles ? messages.detachBody : messages.removeBody) }}
			</p>
			<p class="m-0 leading-normal text-secondary">
				{{ formatMessage(keepFiles ? messages.detachAlternative : messages.removeAlternative) }}
			</p>
		</div>

		<template #actions>
			<div class="flex justify-end gap-2">
				<Button type="outlined" :disabled="submitting" @click="hide">
					<XIcon />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button
					type="colored"
					:color="keepFiles ? 'brand' : 'red'"
					:disabled="submitting"
					@click="confirm"
				>
					<SpinnerIcon v-if="submitting" class="animate-spin" />
					<UnlinkIcon v-else-if="keepFiles" />
					<TrashIcon v-else />
					{{ formatMessage(keepFiles ? messages.detachButton : messages.removeButton) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>
