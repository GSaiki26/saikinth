<script setup lang="ts">
import {
	PlusIcon,
	RotateCounterClockwiseIcon,
	SaveIcon,
	SpinnerIcon,
	TrashIcon,
} from '@modrinth/assets'
import {
	Admonition,
	Button,
	Combobox,
	type ComboboxOption,
	commonMessages,
	defineMessages,
	IconButton,
	injectNotificationManager,
	Input,
	type MessageDescriptor,
	Toggle,
	useVIntl,
} from '@modrinth/ui'
import { useQuery } from '@tanstack/vue-query'
import { computed, ref, watch } from 'vue'

import { injectLocalServerActions } from '@/features/local-servers/actions-context'
import { getAppLibErrorCode, LOCAL_SERVER_ERROR_CODES } from '@/features/local-servers/local-server'
import { localServerPropertiesQueryOptions } from '@/features/local-servers/queries'
import { useLocalServerStatus } from '@/features/local-servers/use-local-server-status'
import { useSaveLocalServerProperties } from '@/features/local-servers/use-save-local-server-properties'
import { toError } from '@/helpers/errors'
import type { ServerProperty } from '@/platform/app-lib/local-servers/types'

import { injectInstanceSettings } from './instance-settings-context'
import ServerIconSection from './server-icon-section.vue'

interface PropertyRow {
	id: number
	key: string
	value: string
}

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const { instance } = injectInstanceSettings()
const localServerActions = injectLocalServerActions()
const instanceId = computed(() => instance.value.id)
const status = useLocalServerStatus(instanceId, true)

const messages = defineMessages({
	heading: {
		id: 'instance.settings.tabs.server-properties.heading',
		defaultMessage: 'Server properties',
	},
	description: {
		id: 'instance.settings.tabs.server-properties.description',
		defaultMessage: 'Settings stored in the server.properties file of this server.',
	},
	notCreated: {
		id: 'instance.settings.tabs.server-properties.not-created',
		defaultMessage:
			"This server has no server.properties file yet. These are Minecraft's defaults; saving creates the file.",
	},
	serverPort: {
		id: 'instance.settings.tabs.server-properties.server-port',
		defaultMessage: 'Port',
	},
	serverPortDescription: {
		id: 'instance.settings.tabs.server-properties.server-port.description',
		defaultMessage: 'The port the server listens on.',
	},
	serverIp: {
		id: 'instance.settings.tabs.server-properties.server-ip',
		defaultMessage: 'Server IP',
	},
	serverIpDescription: {
		id: 'instance.settings.tabs.server-properties.server-ip.description',
		defaultMessage: 'The address the server listens on. Leave empty to listen on every address.',
	},
	motd: {
		id: 'instance.settings.tabs.server-properties.motd',
		defaultMessage: 'Message of the day',
	},
	motdDescription: {
		id: 'instance.settings.tabs.server-properties.motd.description',
		defaultMessage: 'Shown below the server name in the server list.',
	},
	maxPlayers: {
		id: 'instance.settings.tabs.server-properties.max-players',
		defaultMessage: 'Max players',
	},
	difficulty: {
		id: 'instance.settings.tabs.server-properties.difficulty',
		defaultMessage: 'Difficulty',
	},
	gamemode: {
		id: 'instance.settings.tabs.server-properties.gamemode',
		defaultMessage: 'Game mode',
	},
	onlineMode: {
		id: 'instance.settings.tabs.server-properties.online-mode',
		defaultMessage: 'Online mode',
	},
	onlineModeDescription: {
		id: 'instance.settings.tabs.server-properties.online-mode.description',
		defaultMessage: 'Only let players signed in with a Minecraft account join.',
	},
	whiteList: {
		id: 'instance.settings.tabs.server-properties.white-list',
		defaultMessage: 'Whitelist',
	},
	whiteListDescription: {
		id: 'instance.settings.tabs.server-properties.white-list.description',
		defaultMessage: 'Only let players on the whitelist join.',
	},
	pvp: { id: 'instance.settings.tabs.server-properties.pvp', defaultMessage: 'PvP' },
	pvpDescription: {
		id: 'instance.settings.tabs.server-properties.pvp.description',
		defaultMessage: 'Let players damage each other.',
	},
	advanced: {
		id: 'instance.settings.tabs.server-properties.advanced',
		defaultMessage: 'Advanced',
	},
	advancedDescription: {
		id: 'instance.settings.tabs.server-properties.advanced.description',
		defaultMessage: 'Every other property, in the order of the file.',
	},
	keyPlaceholder: {
		id: 'instance.settings.tabs.server-properties.key-placeholder',
		defaultMessage: 'Key',
	},
	valuePlaceholder: {
		id: 'instance.settings.tabs.server-properties.value-placeholder',
		defaultMessage: 'Value',
	},
	addProperty: {
		id: 'instance.settings.tabs.server-properties.add',
		defaultMessage: 'Add property',
	},
	removeProperty: {
		id: 'instance.settings.tabs.server-properties.remove',
		defaultMessage: 'Remove property',
	},
	duplicateKey: {
		id: 'instance.settings.tabs.server-properties.duplicate-key',
		defaultMessage: 'This property is already set. Each property can only appear once.',
	},
	missingKey: {
		id: 'instance.settings.tabs.server-properties.missing-key',
		defaultMessage: 'Enter a property name.',
	},
	saveFailedHeader: {
		id: 'instance.settings.tabs.server-properties.save-failed',
		defaultMessage: 'Server properties could not be saved',
	},
	restartRequiredHeader: {
		id: 'instance.settings.tabs.server-properties.restart-required.header',
		defaultMessage: 'Restart required',
	},
	restartRequiredBody: {
		id: 'instance.settings.tabs.server-properties.restart-required.body',
		defaultMessage: 'The server is running. Restart it to apply the new properties.',
	},
	restart: {
		id: 'instance.settings.tabs.server-properties.restart',
		defaultMessage: 'Restart',
	},
	peaceful: { id: 'instance.settings.tabs.server-properties.peaceful', defaultMessage: 'Peaceful' },
	easy: { id: 'instance.settings.tabs.server-properties.easy', defaultMessage: 'Easy' },
	normal: { id: 'instance.settings.tabs.server-properties.normal', defaultMessage: 'Normal' },
	hard: { id: 'instance.settings.tabs.server-properties.hard', defaultMessage: 'Hard' },
	survival: { id: 'instance.settings.tabs.server-properties.survival', defaultMessage: 'Survival' },
	creative: { id: 'instance.settings.tabs.server-properties.creative', defaultMessage: 'Creative' },
	adventure: {
		id: 'instance.settings.tabs.server-properties.adventure',
		defaultMessage: 'Adventure',
	},
	spectator: {
		id: 'instance.settings.tabs.server-properties.spectator',
		defaultMessage: 'Spectator',
	},
})

const DIFFICULTIES = ['peaceful', 'easy', 'normal', 'hard'] as const
const GAMEMODES = ['survival', 'creative', 'adventure', 'spectator'] as const

const choiceMessages: Record<
	(typeof DIFFICULTIES)[number] | (typeof GAMEMODES)[number],
	MessageDescriptor
> = {
	peaceful: messages.peaceful,
	easy: messages.easy,
	normal: messages.normal,
	hard: messages.hard,
	survival: messages.survival,
	creative: messages.creative,
	adventure: messages.adventure,
	spectator: messages.spectator,
}

const textFields = [
	{ key: 'server-port', label: messages.serverPort, description: messages.serverPortDescription },
	{ key: 'server-ip', label: messages.serverIp, description: messages.serverIpDescription },
	{ key: 'motd', label: messages.motd, description: messages.motdDescription },
	{ key: 'max-players', label: messages.maxPlayers, description: null },
] as const

const choiceFields = [
	{ key: 'difficulty', label: messages.difficulty, choices: DIFFICULTIES },
	{ key: 'gamemode', label: messages.gamemode, choices: GAMEMODES },
] as const

const toggleFields = [
	{
		key: 'online-mode',
		label: messages.onlineMode,
		description: messages.onlineModeDescription,
	},
	{ key: 'white-list', label: messages.whiteList, description: messages.whiteListDescription },
	{ key: 'pvp', label: messages.pvp, description: messages.pvpDescription },
] as const

const commonKeys = new Set<string>([
	...textFields.map((field) => field.key),
	...choiceFields.map((field) => field.key),
	...toggleFields.map((field) => field.key),
])

const propertiesQuery = useQuery(
	computed(() => ({
		...localServerPropertiesQueryOptions(instanceId.value),
		enabled: !!instanceId.value,
	})),
)

let nextRowId = 0
const rows = ref<PropertyRow[]>([])
const advancedRowIds = ref(new Set<number>())
const savedProperties = ref<ServerProperty[]>([])
const fieldErrors = ref<Record<string, string>>({})
const formError = ref<string | null>(null)
const restartRequired = ref(false)

const currentProperties = computed<ServerProperty[]>(() =>
	rows.value
		.filter((row) => row.key.trim() !== '' || row.value !== '')
		.map((row) => ({ key: row.key.trim(), value: row.value })),
)

/** Inline key errors for advanced rows: a missing name, or a name another row already uses. */
const rowKeyErrors = computed(() => {
	const counts = new Map<string, number>()
	for (const row of rows.value) {
		const key = row.key.trim()
		if (key) counts.set(key, (counts.get(key) ?? 0) + 1)
	}
	const errors = new Map<number, string>()
	for (const row of rows.value) {
		if (!advancedRowIds.value.has(row.id)) continue
		const key = row.key.trim()
		if (!key && row.value !== '') errors.set(row.id, formatMessage(messages.missingKey))
		else if (key && (counts.get(key) ?? 0) > 1) {
			errors.set(row.id, formatMessage(messages.duplicateKey))
		}
	}
	return errors
})
const dirty = computed(
	() => JSON.stringify(currentProperties.value) !== JSON.stringify(savedProperties.value),
)
const advancedRows = computed(() => rows.value.filter((row) => advancedRowIds.value.has(row.id)))

function resetRows(properties: ServerProperty[]) {
	rows.value = properties.map((property) => ({ id: nextRowId++, ...property }))
	const seenCommonKeys = new Set<string>()
	advancedRowIds.value = new Set(
		rows.value
			.filter((row) => {
				if (!commonKeys.has(row.key) || seenCommonKeys.has(row.key)) return true
				seenCommonKeys.add(row.key)
				return false
			})
			.map((row) => row.id),
	)
	savedProperties.value = properties.map((property) => ({ ...property }))
	fieldErrors.value = {}
	formError.value = null
}

function firstValue(properties: ServerProperty[], key: string) {
	return properties.find((property) => property.key === key)?.value
}

/**
 * Applies a newer saved file (for example a whitelist toggle from the Players tab) under unsaved
 * edits: keys the user hasn't touched take the new value, keys the user changed keep the edit.
 */
function rebaseRows(latest: ServerProperty[]) {
	const base = savedProperties.value
	const edited = currentProperties.value
	const keys = new Set([...base, ...latest].map((property) => property.key))
	for (const key of keys) {
		const baseValue = firstValue(base, key)
		const latestValue = firstValue(latest, key)
		if (latestValue === baseValue || firstValue(edited, key) !== baseValue) continue
		const row = commonKeys.has(key)
			? findCommonRow(key)
			: advancedRows.value.find((advancedRow) => advancedRow.key.trim() === key)
		if (latestValue === undefined) {
			if (row) removeRow(row.id)
		} else if (row) {
			row.value = latestValue
		} else {
			const added = { id: nextRowId++, key, value: latestValue }
			rows.value.push(added)
			if (!commonKeys.has(key)) advancedRowIds.value = new Set([...advancedRowIds.value, added.id])
		}
	}
	savedProperties.value = latest.map((property) => ({ ...property }))
}

watch(
	() => propertiesQuery.data.value,
	(data) => {
		if (!data) return
		if (dirty.value) rebaseRows(data.properties)
		else resetRows(data.properties)
	},
	{ immediate: true },
)

watch(propertiesQuery.error, (error) => {
	if (error) handleError(toError(error))
})

function findCommonRow(key: string) {
	return rows.value.find((row) => !advancedRowIds.value.has(row.id) && row.key === key)
}

function getValue(key: string) {
	return findCommonRow(key)?.value ?? ''
}

function setValue(key: string, value: string) {
	const row = findCommonRow(key)
	if (row) row.value = value
	else rows.value.push({ id: nextRowId++, key, value })
}

/** Old server.properties files may store a choice as its index. */
function getChoice(key: string, choices: readonly string[]) {
	const value = getValue(key)
	return /^\d+$/.test(value) ? (choices[Number(value)] ?? value) : value
}

function choiceOptions(
	choices: readonly (keyof typeof choiceMessages)[],
): ComboboxOption<string>[] {
	return choices.map((choice) => ({ value: choice, label: formatMessage(choiceMessages[choice]) }))
}

function addRow() {
	const row = { id: nextRowId++, key: '', value: '' }
	rows.value.push(row)
	advancedRowIds.value = new Set([...advancedRowIds.value, row.id])
}

function removeRow(id: number) {
	rows.value = rows.value.filter((row) => row.id !== id)
	const next = new Set(advancedRowIds.value)
	next.delete(id)
	advancedRowIds.value = next
}

function discard() {
	resetRows(propertiesQuery.data.value?.properties ?? savedProperties.value)
}

function invalidPropertyKey(error: unknown) {
	if (getAppLibErrorCode(error) !== LOCAL_SERVER_ERROR_CODES.invalidServerProperty) return null
	return toError(error).message.match(/server property (.*?): /)?.[1] ?? null
}

const saveMutation = useSaveLocalServerProperties()

/** Whether a field or advanced row displays errors for this key. */
function isKeyShown(key: string) {
	return (
		commonKeys.has(key) ||
		advancedRows.value.some((row) => row.key.trim() === key && !rowKeyErrors.value.has(row.id))
	)
}

const canSave = computed(
	() => dirty.value && rowKeyErrors.value.size === 0 && !saveMutation.isPending.value,
)

function save() {
	if (!canSave.value) return
	fieldErrors.value = {}
	formError.value = null
	saveMutation.mutate(
		{ instanceId: instanceId.value, properties: currentProperties.value },
		{
			onSuccess: (result) => {
				resetRows(result.properties)
				restartRequired.value = result.restart_required
			},
			onError: (error) => {
				if (getAppLibErrorCode(error) !== LOCAL_SERVER_ERROR_CODES.invalidServerProperty) {
					handleError(toError(error))
					return
				}
				const message = toError(error).message
				const key = invalidPropertyKey(error)
				if (key !== null && isKeyShown(key)) fieldErrors.value = { [key]: message }
				else formError.value = message
			},
		},
	)
}

async function restart() {
	restartRequired.value = false
	await localServerActions.restart(instanceId.value)
}

function fieldLabel(descriptor: MessageDescriptor) {
	return formatMessage(descriptor)
}
</script>

<template>
	<div class="flex flex-col gap-6">
		<div class="flex flex-col gap-1">
			<h2 class="m-0 text-lg font-extrabold text-contrast">
				{{ formatMessage(messages.heading) }}
			</h2>
			<p class="m-0 text-secondary">{{ formatMessage(messages.description) }}</p>
		</div>

		<ServerIconSection :instance-id="instanceId" />

		<Admonition
			v-if="restartRequired && status.active.value"
			type="warning"
			:header="formatMessage(messages.restartRequiredHeader)"
			:body="formatMessage(messages.restartRequiredBody)"
		>
			<template #actions>
				<Button type="colored" color="orange" @click="restart">
					<RotateCounterClockwiseIcon />
					{{ formatMessage(messages.restart) }}
				</Button>
			</template>
		</Admonition>

		<Admonition
			v-if="propertiesQuery.data.value && !propertiesQuery.data.value.exists"
			type="info"
			:body="formatMessage(messages.notCreated)"
		/>

		<section v-for="field in textFields" :key="field.key" class="flex flex-col gap-2.5">
			<h3 class="m-0 text-base font-semibold text-contrast">{{ fieldLabel(field.label) }}</h3>
			<Input
				:id="`server-property-${field.key}`"
				:model-value="getValue(field.key)"
				autocomplete="off"
				wrapper-class="w-full"
				@update:model-value="(value) => setValue(field.key, value == null ? '' : String(value))"
			/>
			<p v-if="field.description" class="m-0">{{ fieldLabel(field.description) }}</p>
			<p v-if="fieldErrors[field.key]" class="m-0 text-red">{{ fieldErrors[field.key] }}</p>
		</section>

		<section v-for="field in choiceFields" :key="field.key" class="flex flex-col gap-2.5">
			<h3 class="m-0 text-base font-semibold text-contrast">{{ fieldLabel(field.label) }}</h3>
			<Combobox
				:model-value="getChoice(field.key, field.choices)"
				:options="choiceOptions(field.choices)"
				@update:model-value="(value) => setValue(field.key, value)"
			/>
			<p v-if="fieldErrors[field.key]" class="m-0 text-red">{{ fieldErrors[field.key] }}</p>
		</section>

		<section
			v-for="field in toggleFields"
			:key="field.key"
			class="flex items-center justify-between gap-4"
		>
			<div class="flex flex-col gap-1">
				<h3 class="m-0 text-base font-semibold text-contrast">{{ fieldLabel(field.label) }}</h3>
				<p class="m-0">{{ fieldLabel(field.description) }}</p>
				<p v-if="fieldErrors[field.key]" class="m-0 text-red">{{ fieldErrors[field.key] }}</p>
			</div>
			<Toggle
				:id="`server-property-${field.key}`"
				:model-value="getValue(field.key) === 'true'"
				@update:model-value="(value) => setValue(field.key, String(!!value))"
			/>
		</section>

		<section class="flex flex-col gap-2.5">
			<div class="flex flex-col gap-1">
				<h3 class="m-0 text-base font-semibold text-contrast">
					{{ formatMessage(messages.advanced) }}
				</h3>
				<p class="m-0">{{ formatMessage(messages.advancedDescription) }}</p>
			</div>
			<div v-for="row in advancedRows" :key="row.id" class="flex flex-col gap-1">
				<div class="flex items-center gap-2">
					<Input
						v-model="row.key"
						autocomplete="off"
						:placeholder="formatMessage(messages.keyPlaceholder)"
						wrapper-class="w-2/5"
					/>
					<Input
						v-model="row.value"
						autocomplete="off"
						:placeholder="formatMessage(messages.valuePlaceholder)"
						wrapper-class="flex-1"
					/>
					<IconButton
						v-tooltip="formatMessage(messages.removeProperty)"
						:label="formatMessage(messages.removeProperty)"
						@click="removeRow(row.id)"
					>
						<TrashIcon />
					</IconButton>
				</div>
				<p v-if="rowKeyErrors.get(row.id)" class="m-0 text-red">
					{{ rowKeyErrors.get(row.id) }}
				</p>
				<p v-else-if="fieldErrors[row.key.trim()]" class="m-0 text-red">
					{{ fieldErrors[row.key.trim()] }}
				</p>
			</div>
			<div>
				<Button @click="addRow">
					<PlusIcon />
					{{ formatMessage(messages.addProperty) }}
				</Button>
			</div>
		</section>

		<Admonition
			v-if="formError"
			type="critical"
			:header="formatMessage(messages.saveFailedHeader)"
			:body="formError"
		/>

		<div class="flex justify-end gap-2">
			<Button type="outlined" :disabled="!dirty || saveMutation.isPending.value" @click="discard">
				<RotateCounterClockwiseIcon />
				{{ formatMessage(commonMessages.resetButton) }}
			</Button>
			<Button type="colored" color="brand" :disabled="!canSave" @click="save">
				<SpinnerIcon v-if="saveMutation.isPending.value" class="animate-spin" />
				<SaveIcon v-else />
				{{ formatMessage(commonMessages.saveButton) }}
			</Button>
		</div>
	</div>
</template>
