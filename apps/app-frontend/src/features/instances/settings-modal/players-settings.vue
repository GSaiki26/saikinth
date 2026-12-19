<script setup lang="ts">
import { PlusIcon, RotateCounterClockwiseIcon, SpinnerIcon, TrashIcon } from '@modrinth/assets'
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
import { useMutation, useQuery, useQueryClient } from '@tanstack/vue-query'
import { computed, onBeforeUnmount, reactive, ref, watch } from 'vue'

import { injectLocalServerActions } from '@/features/local-servers/actions-context'
import {
	getAppLibErrorCode,
	isValidPlayerName,
	LOCAL_SERVER_ERROR_CODES,
	OPERATOR_LEVELS,
} from '@/features/local-servers/local-server'
import {
	localServerAccessListsQueryOptions,
	localServerKeys,
	localServerPropertiesQueryOptions,
} from '@/features/local-servers/queries'
import { useLocalServerStatus } from '@/features/local-servers/use-local-server-status'
import { useSaveLocalServerProperties } from '@/features/local-servers/use-save-local-server-properties'
import { toError } from '@/helpers/errors'
import {
	addLocalServerAccess,
	removeLocalServerAccess,
} from '@/platform/app-lib/local-servers/commands'
import type {
	AccessListAdd,
	AccessListKind,
	AccessListRemove,
	LocalServerAccessLists,
	ServerProperty,
} from '@/platform/app-lib/local-servers/types'

import { injectInstanceSettings } from './instance-settings-context'

interface AccessRow {
	key: string
	label: string
	detail: string | null
}

interface AccessDraft {
	value: string
	level: number
	reason: string
}

/** Delay before re-reading the lists after a running server accepted a change it has not saved yet. */
const PENDING_REFETCH_DELAY_MS = 3000
const DEFAULT_OPERATOR_LEVEL = 4

const { formatMessage } = useVIntl()
const { handleError } = injectNotificationManager()
const queryClient = useQueryClient()
const { instance } = injectInstanceSettings()
const localServerActions = injectLocalServerActions()
const instanceId = computed(() => instance.value.id)
const status = useLocalServerStatus(instanceId, true)

const messages = defineMessages({
	heading: {
		id: 'instance.settings.tabs.players.heading',
		defaultMessage: 'Players',
	},
	description: {
		id: 'instance.settings.tabs.players.description',
		defaultMessage: 'Manage who can join this server and who can use its commands.',
	},
	applying: {
		id: 'instance.settings.tabs.players.applying',
		defaultMessage: 'Applying changes on the running server…',
	},
	whiteList: {
		id: 'instance.settings.tabs.players.white-list',
		defaultMessage: 'Whitelist',
	},
	whiteListDescription: {
		id: 'instance.settings.tabs.players.white-list.description',
		defaultMessage: 'Only let players on the whitelist join.',
	},
	enforceWhitelist: {
		id: 'instance.settings.tabs.players.enforce-whitelist',
		defaultMessage: 'Enforce whitelist',
	},
	enforceWhitelistDescription: {
		id: 'instance.settings.tabs.players.enforce-whitelist.description',
		defaultMessage:
			'Kick online players who are not on the whitelist when it is turned on or reloaded.',
	},
	restartRequiredHeader: {
		id: 'instance.settings.tabs.players.restart-required.header',
		defaultMessage: 'Restart required',
	},
	restartRequiredBody: {
		id: 'instance.settings.tabs.players.restart-required.body',
		defaultMessage: 'The server is running. Restart it to apply the whitelist setting.',
	},
	restart: {
		id: 'instance.settings.tabs.players.restart',
		defaultMessage: 'Restart',
	},
	whitelistHeading: {
		id: 'instance.settings.tabs.players.whitelist.heading',
		defaultMessage: 'Whitelisted players',
	},
	whitelistDescription: {
		id: 'instance.settings.tabs.players.whitelist.description',
		defaultMessage: 'Players allowed to join while the whitelist is on.',
	},
	whitelistEmpty: {
		id: 'instance.settings.tabs.players.whitelist.empty',
		defaultMessage: 'No players are on the whitelist.',
	},
	opsHeading: {
		id: 'instance.settings.tabs.players.ops.heading',
		defaultMessage: 'Operators',
	},
	opsDescription: {
		id: 'instance.settings.tabs.players.ops.description',
		defaultMessage: 'Players who can use server commands up to their permission level.',
	},
	opsEmpty: {
		id: 'instance.settings.tabs.players.ops.empty',
		defaultMessage: 'No players are operators.',
	},
	bannedPlayersHeading: {
		id: 'instance.settings.tabs.players.banned-players.heading',
		defaultMessage: 'Banned players',
	},
	bannedPlayersDescription: {
		id: 'instance.settings.tabs.players.banned-players.description',
		defaultMessage: 'Players who cannot join this server.',
	},
	bannedPlayersEmpty: {
		id: 'instance.settings.tabs.players.banned-players.empty',
		defaultMessage: 'No players are banned.',
	},
	bannedIpsHeading: {
		id: 'instance.settings.tabs.players.banned-ips.heading',
		defaultMessage: 'Banned IPs',
	},
	bannedIpsDescription: {
		id: 'instance.settings.tabs.players.banned-ips.description',
		defaultMessage: 'IP addresses that cannot connect to this server.',
	},
	bannedIpsEmpty: {
		id: 'instance.settings.tabs.players.banned-ips.empty',
		defaultMessage: 'No IP addresses are banned.',
	},
	playerNamePlaceholder: {
		id: 'instance.settings.tabs.players.player-name-placeholder',
		defaultMessage: 'Player name',
	},
	ipPlaceholder: {
		id: 'instance.settings.tabs.players.ip-placeholder',
		defaultMessage: 'IP address',
	},
	reasonPlaceholder: {
		id: 'instance.settings.tabs.players.reason-placeholder',
		defaultMessage: 'Reason (optional)',
	},
	operatorLevel: {
		id: 'instance.settings.tabs.players.operator-level',
		defaultMessage: 'Permission level {level}',
	},
	add: {
		id: 'instance.settings.tabs.players.add',
		defaultMessage: 'Add',
	},
	ipRequired: {
		id: 'instance.settings.tabs.players.ip-required',
		defaultMessage: 'Enter an IP address.',
	},
	invalidPlayerName: {
		id: 'instance.settings.tabs.players.invalid-player-name',
		defaultMessage: 'Enter a valid player name: 1 to 16 letters, numbers or underscores.',
	},
	invalidIp: {
		id: 'instance.settings.tabs.players.invalid-ip',
		defaultMessage: 'Enter a valid IP address.',
	},
	playerNotFound: {
		id: 'instance.settings.tabs.players.player-not-found',
		defaultMessage: 'No Minecraft account uses this name.',
	},
	playerLookupFailed: {
		id: 'instance.settings.tabs.players.player-lookup-failed',
		defaultMessage: 'The player could not be looked up. Check your connection and try again.',
	},
	invalidOpLevel: {
		id: 'instance.settings.tabs.players.invalid-op-level',
		defaultMessage: 'Choose a permission level from 1 to 4.',
	},
	stopToRemove: {
		id: 'instance.settings.tabs.players.stop-to-remove',
		defaultMessage: 'Stop the server to remove this entry.',
	},
})

const ADD_ERROR_MESSAGES: Record<string, MessageDescriptor> = {
	[LOCAL_SERVER_ERROR_CODES.invalidPlayerName]: messages.invalidPlayerName,
	[LOCAL_SERVER_ERROR_CODES.invalidIp]: messages.invalidIp,
	[LOCAL_SERVER_ERROR_CODES.playerNotFound]: messages.playerNotFound,
	[LOCAL_SERVER_ERROR_CODES.playerLookupFailed]: messages.playerLookupFailed,
	[LOCAL_SERVER_ERROR_CODES.invalidOpLevel]: messages.invalidOpLevel,
}

const REMOVE_ERROR_MESSAGES: Record<string, MessageDescriptor> = {
	[LOCAL_SERVER_ERROR_CODES.alreadyRunning]: messages.stopToRemove,
}

const ACCESS_LIST_KINDS: readonly AccessListKind[] = [
	'whitelist',
	'ops',
	'banned_players',
	'banned_ips',
]

const SECTION_MESSAGES: Record<
	AccessListKind,
	{ heading: MessageDescriptor; description: MessageDescriptor; empty: MessageDescriptor }
> = {
	whitelist: {
		heading: messages.whitelistHeading,
		description: messages.whitelistDescription,
		empty: messages.whitelistEmpty,
	},
	ops: {
		heading: messages.opsHeading,
		description: messages.opsDescription,
		empty: messages.opsEmpty,
	},
	banned_players: {
		heading: messages.bannedPlayersHeading,
		description: messages.bannedPlayersDescription,
		empty: messages.bannedPlayersEmpty,
	},
	banned_ips: {
		heading: messages.bannedIpsHeading,
		description: messages.bannedIpsDescription,
		empty: messages.bannedIpsEmpty,
	},
}

const toggleFields = [
	{
		key: 'white-list',
		label: messages.whiteList,
		description: messages.whiteListDescription,
	},
	{
		key: 'enforce-whitelist',
		label: messages.enforceWhitelist,
		description: messages.enforceWhitelistDescription,
	},
] as const

const accessListsQuery = useQuery(
	computed(() => ({
		...localServerAccessListsQueryOptions(instanceId.value),
		enabled: !!instanceId.value,
	})),
)

const propertiesQuery = useQuery(
	computed(() => ({
		...localServerPropertiesQueryOptions(instanceId.value),
		enabled: !!instanceId.value,
	})),
)

watch(accessListsQuery.error, (error) => {
	if (error) handleError(toError(error))
})

watch(propertiesQuery.error, (error) => {
	if (error) handleError(toError(error))
})

function emptyDraft(): AccessDraft {
	return { value: '', level: DEFAULT_OPERATOR_LEVEL, reason: '' }
}

const drafts = reactive<Record<AccessListKind, AccessDraft>>({
	whitelist: emptyDraft(),
	ops: emptyDraft(),
	banned_players: emptyDraft(),
	banned_ips: emptyDraft(),
})
const addErrors = reactive<Record<AccessListKind, string | null>>({
	whitelist: null,
	ops: null,
	banned_players: null,
	banned_ips: null,
})
const applying = ref(false)
const restartRequired = ref(false)
let refetchTimer: ReturnType<typeof setTimeout> | undefined

onBeforeUnmount(() => clearTimeout(refetchTimer))

function rowsOf(lists: LocalServerAccessLists | undefined, kind: AccessListKind): AccessRow[] {
	if (!lists) return []
	switch (kind) {
		case 'whitelist':
			return lists.whitelist.map((player) => ({
				key: player.name || player.uuid,
				label: player.name || player.uuid,
				detail: null,
			}))
		case 'ops':
			return lists.ops.map((op) => ({
				key: op.name || op.uuid,
				label: op.name || op.uuid,
				detail: formatMessage(messages.operatorLevel, { level: op.level }),
			}))
		case 'banned_players':
			return lists.banned_players.map((ban) => ({
				key: ban.name || ban.uuid,
				label: ban.name || ban.uuid,
				detail: ban.reason || null,
			}))
		case 'banned_ips':
			return lists.banned_ips.map((ban) => ({
				key: ban.ip,
				label: ban.ip,
				detail: ban.reason || null,
			}))
	}
}

const sections = computed(() =>
	ACCESS_LIST_KINDS.map((kind) => ({
		kind,
		...SECTION_MESSAGES[kind],
		rows: rowsOf(accessListsQuery.data.value, kind),
	})),
)

const levelOptions: ComboboxOption<number>[] = OPERATOR_LEVELS.map((level) => ({
	value: level,
	label: formatMessage(messages.operatorLevel, { level }),
}))

function setAddError(kind: AccessListKind, message: string | null) {
	addErrors[kind] = message
}

function accessErrorMessage(error: unknown, errorMessages: Record<string, MessageDescriptor>) {
	const code = getAppLibErrorCode(error)
	const descriptor = code ? errorMessages[code] : undefined
	return descriptor ? formatMessage(descriptor) : toError(error).message
}

/**
 * Stores the lists a command returned. When the running server has not saved the change yet, the
 * lists are read once more after a short delay.
 */
function applyLists(id: string, lists: LocalServerAccessLists) {
	queryClient.setQueryData(localServerKeys.accessLists(id), lists)
	if (!lists.pending) return
	applying.value = true
	clearTimeout(refetchTimer)
	refetchTimer = setTimeout(() => {
		refetchTimer = undefined
		queryClient.invalidateQueries({ queryKey: localServerKeys.accessLists(id) }).finally(() => {
			applying.value = false
		})
	}, PENDING_REFETCH_DELAY_MS)
}

const addMutation = useMutation({
	mutationFn: ({ id, entry }: { id: string; entry: AccessListAdd }) =>
		addLocalServerAccess(id, entry),
	onMutate: ({ entry }) => setAddError(entry.kind, null),
	onSuccess: (lists, { id, entry }) => {
		applyLists(id, lists)
		drafts[entry.kind] = emptyDraft()
	},
	onError: (error, { entry }) =>
		setAddError(entry.kind, accessErrorMessage(error, ADD_ERROR_MESSAGES)),
})

const removeMutation = useMutation({
	mutationFn: ({ id, entry }: { id: string; entry: AccessListRemove }) =>
		removeLocalServerAccess(id, entry),
	onSuccess: (lists, { id }) => applyLists(id, lists),
	onError: (error) => handleError(new Error(accessErrorMessage(error, REMOVE_ERROR_MESSAGES))),
})

const busy = computed(() => addMutation.isPending.value || removeMutation.isPending.value)

function isAdding(kind: AccessListKind) {
	return addMutation.isPending.value && addMutation.variables.value?.entry.kind === kind
}

function isRemoving(kind: AccessListKind, key: string) {
	const entry = removeMutation.variables.value?.entry
	return removeMutation.isPending.value && entry?.kind === kind && entry.key === key
}

function buildEntry(kind: AccessListKind): AccessListAdd | string {
	const draft = drafts[kind]
	const value = draft.value.trim()
	const reason = draft.reason.trim() || null
	if (kind === 'banned_ips') {
		return value ? { kind, ip: value, reason } : formatMessage(messages.ipRequired)
	}
	if (!isValidPlayerName(value)) return formatMessage(messages.invalidPlayerName)
	switch (kind) {
		case 'ops':
			return { kind, name: value, level: draft.level }
		case 'banned_players':
			return { kind, name: value, reason }
		case 'whitelist':
			return { kind, name: value }
	}
}

function add(kind: AccessListKind) {
	if (busy.value) return
	const entry = buildEntry(kind)
	if (typeof entry === 'string') {
		setAddError(kind, entry)
		return
	}
	addMutation.mutate({ id: instanceId.value, entry })
}

function remove(kind: AccessListKind, key: string) {
	if (busy.value) return
	removeMutation.mutate({ id: instanceId.value, entry: { kind, key } })
}

const saveProperties = useSaveLocalServerProperties()

/** The properties shown by the toggles: the ones being saved, otherwise the saved file. */
const shownProperties = computed<ServerProperty[]>(() =>
	saveProperties.isPending.value && saveProperties.variables.value
		? saveProperties.variables.value.properties
		: (propertiesQuery.data.value?.properties ?? []),
)

function isPropertyOn(key: string) {
	return shownProperties.value.find((property) => property.key === key)?.value === 'true'
}

/** Sets one boolean property, keeping the rest of the file, and saves it like the properties tab. */
function setProperty(key: string, on: boolean) {
	const current = propertiesQuery.data.value
	if (!current || saveProperties.isPending.value) return
	const value = String(on)
	let found = false
	const properties = current.properties.map((property) => {
		if (found || property.key !== key) return property
		found = true
		return { key, value }
	})
	if (!found) properties.push({ key, value })
	saveProperties.mutate(
		{ instanceId: instanceId.value, properties },
		{
			onSuccess: (result) => {
				restartRequired.value = result.restart_required
			},
			onError: (error) => handleError(toError(error)),
		},
	)
}

async function restart() {
	restartRequired.value = false
	await localServerActions.restart(instanceId.value)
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

		<section
			v-for="field in toggleFields"
			:key="field.key"
			class="flex items-center justify-between gap-4"
		>
			<div class="flex flex-col gap-1">
				<h3 class="m-0 text-base font-semibold text-contrast">
					{{ formatMessage(field.label) }}
				</h3>
				<p class="m-0">{{ formatMessage(field.description) }}</p>
			</div>
			<Toggle
				:id="`players-property-${field.key}`"
				:model-value="isPropertyOn(field.key)"
				:disabled="!propertiesQuery.data.value || saveProperties.isPending.value"
				@update:model-value="(value) => setProperty(field.key, !!value)"
			/>
		</section>

		<p v-if="applying" class="m-0 flex items-center gap-2 text-secondary">
			<SpinnerIcon class="animate-spin" />
			{{ formatMessage(messages.applying) }}
		</p>

		<section v-for="section in sections" :key="section.kind" class="flex flex-col gap-2.5">
			<div class="flex flex-col gap-1">
				<h3 class="m-0 text-base font-semibold text-contrast">
					{{ formatMessage(section.heading) }}
				</h3>
				<p class="m-0">{{ formatMessage(section.description) }}</p>
			</div>

			<ul v-if="section.rows.length > 0" class="m-0 flex list-none flex-col gap-1 p-0">
				<li
					v-for="row in section.rows"
					:key="row.key"
					class="flex items-center justify-between gap-2 rounded-xl bg-surface-4 py-1 pl-3 pr-1"
				>
					<div class="flex min-w-0 flex-col">
						<span class="truncate font-semibold text-contrast">{{ row.label }}</span>
						<span v-if="row.detail" class="truncate text-sm text-secondary">
							{{ row.detail }}
						</span>
					</div>
					<IconButton
						v-tooltip="formatMessage(commonMessages.removeButton)"
						:label="formatMessage(commonMessages.removeButton)"
						:disabled="busy"
						@click="remove(section.kind, row.key)"
					>
						<SpinnerIcon v-if="isRemoving(section.kind, row.key)" class="animate-spin" />
						<TrashIcon v-else />
					</IconButton>
				</li>
			</ul>
			<p v-else-if="accessListsQuery.data.value" class="m-0 text-secondary">
				{{ formatMessage(section.empty) }}
			</p>

			<form class="flex flex-wrap items-center gap-2" @submit.prevent="add(section.kind)">
				<Input
					v-model="drafts[section.kind].value"
					autocomplete="off"
					:maxlength="section.kind === 'banned_ips' ? undefined : 16"
					:placeholder="
						formatMessage(
							section.kind === 'banned_ips'
								? messages.ipPlaceholder
								: messages.playerNamePlaceholder,
						)
					"
					:spellcheck="false"
					wrapper-class="min-w-40 flex-1"
				/>
				<Combobox
					v-if="section.kind === 'ops'"
					v-model="drafts.ops.level"
					:options="levelOptions"
					class="w-56"
				/>
				<Input
					v-if="section.kind === 'banned_players' || section.kind === 'banned_ips'"
					v-model="drafts[section.kind].reason"
					autocomplete="off"
					:placeholder="formatMessage(messages.reasonPlaceholder)"
					wrapper-class="min-w-40 flex-1"
				/>
				<Button native-type="submit" :disabled="busy" :loading="isAdding(section.kind)">
					<PlusIcon />
					{{ formatMessage(messages.add) }}
				</Button>
			</form>
			<p v-if="addErrors[section.kind]" class="m-0 text-red">{{ addErrors[section.kind] }}</p>
		</section>
	</div>
</template>
