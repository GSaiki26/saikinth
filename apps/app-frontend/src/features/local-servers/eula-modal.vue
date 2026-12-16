<script setup lang="ts">
import { CheckIcon, ExternalIcon, XIcon } from '@modrinth/assets'
import {
	AutoLink,
	Button,
	commonMessages,
	defineMessages,
	injectNotificationManager,
	IntlFormatted,
	NewModal,
	useVIntl,
} from '@modrinth/ui'
import { ref } from 'vue'

import { toError } from '@/helpers/errors'
import { openExternalUrl } from '@/platform/external-links'

import { MINECRAFT_EULA_URL } from './local-server'

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()

const messages = defineMessages({
	header: {
		id: 'app.local-server.eula.header',
		defaultMessage: 'Minecraft EULA',
	},
	description: {
		id: 'app.local-server.eula.description',
		defaultMessage:
			'To run a Minecraft server, you need to agree to the <link>Minecraft End User License Agreement</link>. Accepting it is recorded in the eula.txt file of this server.',
	},
	readEula: {
		id: 'app.local-server.eula.read',
		defaultMessage: 'Read the EULA',
	},
	accept: {
		id: 'app.local-server.eula.accept',
		defaultMessage: 'Accept and start',
	},
})

const modal = ref<InstanceType<typeof NewModal>>()
let resolvePending: ((accepted: boolean) => void) | null = null

function settle(accepted: boolean) {
	const resolve = resolvePending
	resolvePending = null
	resolve?.(accepted)
}

/** Resolves `true` when the user accepts the EULA, `false` when the modal is closed otherwise. */
function confirm(): Promise<boolean> {
	settle(false)
	return new Promise((resolve) => {
		resolvePending = resolve
		modal.value?.show()
	})
}

function accept() {
	settle(true)
	modal.value?.hide()
}

function cancel() {
	modal.value?.hide()
}

function openEula() {
	openExternalUrl(MINECRAFT_EULA_URL).catch((error) => handleError(toError(error)))
}

defineExpose({ confirm })
</script>

<template>
	<NewModal
		ref="modal"
		:header="formatMessage(messages.header)"
		width="32rem"
		max-width="32rem"
		:on-hide="() => settle(false)"
	>
		<div class="flex flex-col gap-4">
			<p class="m-0 leading-normal text-primary">
				<IntlFormatted :message-id="messages.description">
					<template #link="{ children }">
						<AutoLink
							:to="openEula"
							link-class="text-[length:inherit] leading-[inherit] text-blue hover:underline"
						>
							<component :is="() => children" />
						</AutoLink>
					</template>
				</IntlFormatted>
			</p>
		</div>

		<template #actions>
			<div class="flex flex-wrap justify-end gap-2">
				<Button type="quiet" @click="openEula">
					<ExternalIcon />
					{{ formatMessage(messages.readEula) }}
				</Button>
				<Button type="outlined" @click="cancel">
					<XIcon />
					{{ formatMessage(commonMessages.cancelButton) }}
				</Button>
				<Button type="colored" color="brand" @click="accept">
					<CheckIcon />
					{{ formatMessage(messages.accept) }}
				</Button>
			</div>
		</template>
	</NewModal>
</template>
