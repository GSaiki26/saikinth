<template>
	<PageHeader :title="instance.name" row-class="md:items-center">
		<template #leading>
			<PageHeaderBackButton
				:label="formatMessage(commonMessages.backButton)"
				:hidden="!browseTransition.active"
				inert
				aria-hidden="true"
			/>
			<Avatar
				:src="iconSrc"
				:alt="instance.name"
				size="64px"
				:tint-by="instance.id"
				pad-transparent-corners
			/>
		</template>

		<template #badges>
			<InstanceHeaderBadges :instance="instance" />
		</template>

		<template #metadata>
			<InstanceHeaderServerMetadata
				v-if="isServerInstance"
				:loading-server-ping="loadingServerPing"
				:players-online="playersOnline"
				:status-online="statusOnline"
				:hosting-status="hostingStatus"
				:ping="ping"
				:minecraft-server="minecraftServer"
				:show-instance-play-time="showInstancePlayTime"
				:playtime-label="playtimeLabel ?? formatMessage(playtimeMessages.neverPlayed)"
			>
				<PageHeaderMetadataFadeItem :shown="browseTransition.active">
					{{ browseHeading }}
				</PageHeaderMetadataFadeItem>
			</InstanceHeaderServerMetadata>
			<PageHeaderMetadata v-else>
				<PageHeaderMetadataItem
					v-if="isLocalServer"
					:icon="ServerIcon"
					:class="{ '!text-red': localServerState === 'crashed' }"
				>
					{{ localServerStatusLabel }}
				</PageHeaderMetadataItem>
				<InstanceMetadataItems
					:instance="instance"
					:show-instance-play-time="showInstancePlayTime"
					:hide-play-stats="isLocalServer"
				/>
				<PageHeaderMetadataFadeItem :shown="browseTransition.active">
					{{ browseHeading }}
				</PageHeaderMetadataFadeItem>
			</PageHeaderMetadata>
		</template>

		<template #actions>
			<PageHeaderActions :fade-in="browseTransition.arrived" :fade-out="browseTransition.leaving">
				<template v-if="isLocalServer && localServerState === 'stopping'">
					<Button type="colored" color="red" size="xl" native-type="button" disabled>
						<StopCircleIcon />
						{{ formatMessage(messages.stopping) }}
					</Button>
					<Button type="outlined" color="red" size="xl" native-type="button" @click="emit('kill')">
						<SkullIcon />
						{{ formatMessage(messages.kill) }}
					</Button>
				</template>
				<Button
					v-else-if="playing"
					type="colored"
					color="red"
					size="xl"
					native-type="button"
					:disabled="stopping"
					@click="emit('stop')"
				>
					<StopCircleIcon />
					{{
						stopping ? formatMessage(messages.stopping) : formatMessage(commonMessages.stopButton)
					}}
				</Button>
				<Button
					v-else-if="isInstalling"
					type="colored"
					color="brand"
					size="xl"
					native-type="button"
					disabled
				>
					{{ formatMessage(commonMessages.installingLabel) }}
				</Button>
				<Button
					v-else-if="instance.launch_blocked"
					v-tooltip="formatMessage(messages.lockedPlayTooltip)"
					type="colored"
					color="brand"
					size="xl"
					native-type="button"
					disabled
				>
					<PlayIcon />
					{{ formatMessage(commonMessages.playButton) }}
				</Button>
				<Button
					v-else-if="instance.install_stage !== 'installed'"
					type="colored"
					color="brand"
					size="xl"
					native-type="button"
					@click="emit('repair')"
				>
					<DownloadIcon />
					{{ formatMessage(messages.repair) }}
				</Button>
				<SplitButton
					v-else-if="!loading && isServerInstance"
					type="colored"
					color="brand"
					size="xl"
					:options="serverPlayOptions"
					:menu-label="formatMessage(messages.launchInstance)"
					@click="emit('playServer')"
				>
					<PlayIcon />
					{{ formatMessage(commonMessages.playButton) }}
				</SplitButton>
				<Button
					v-else-if="!loading"
					type="colored"
					color="brand"
					size="xl"
					native-type="button"
					@click="emit('play')"
				>
					<PlayIcon />
					{{ formatMessage(isLocalServer ? messages.start : commonMessages.playButton) }}
				</Button>
				<Button v-else type="colored" color="brand" size="xl" native-type="button" disabled>{{
					formatMessage(messages.starting)
				}}</Button>

				<IconButton
					v-tooltip="formatMessage(messages.instanceSettings)"
					size="xl"
					:label="formatMessage(messages.instanceSettings)"
					native-type="button"
					@click="emit('settings')"
				>
					<SettingsIcon />
				</IconButton>
				<TeleportOverflowMenu
					type="quiet"
					size="xl"
					:label="formatMessage(messages.moreActions)"
					:tooltip="formatMessage(messages.moreActions)"
					:options="moreActions"
				>
					<MoreVerticalIcon />
				</TeleportOverflowMenu>
			</PageHeaderActions>
		</template>
	</PageHeader>
</template>

<script setup lang="ts">
import type { Labrinth, SharedInstances } from '@modrinth/api-client'
import {
	DownloadIcon,
	MoreVerticalIcon,
	PackageIcon,
	PlayIcon,
	ReportIcon,
	ServerIcon,
	SettingsIcon,
	SkullIcon,
	StopCircleIcon,
} from '@modrinth/assets'
import { Button, IconButton, SplitButton, TeleportOverflowMenu } from '@modrinth/ui'
import {
	Avatar,
	type ButtonMenuOption,
	commonMessages,
	defineMessages,
	PageHeader,
	PageHeaderActions,
	PageHeaderBackButton,
	PageHeaderMetadata,
	PageHeaderMetadataFadeItem,
	type RouteLinkTransition,
	useVIntl,
} from '@modrinth/ui'
import { computed } from 'vue'

import { instanceBrowseHeadingMessage } from '@/features/browse/use-instance-browse-target'
import InstanceHeaderBadges from '@/features/instances/InstanceHeaderBadges.vue'
import InstanceMetadataItems from '@/features/instances/InstanceMetadataItems.vue'
import { formatPlaytime, playtimeMessages } from '@/features/instances/playtime'
import { useInstanceMenu } from '@/features/instances/use-instance-menu'
import type { GameInstance } from '@/helpers/types'
import type { LocalServerState } from '@/platform/app-lib/local-servers/types'

import InstanceHeaderServerMetadata from './instance-page-header-server-metadata.vue'

const messages = defineMessages({
	exportModpack: {
		id: 'instance.action.export-modpack',
		defaultMessage: 'Export modpack',
	},
	instanceSettings: {
		id: 'instance.action.settings',
		defaultMessage: 'Instance settings',
	},
	launchInstance: {
		id: 'instance.action.launch-instance',
		defaultMessage: 'Launch instance',
	},
	moreActions: {
		id: 'instance.action.more-actions',
		defaultMessage: 'More actions',
	},
	repair: {
		id: 'instance.action.repair',
		defaultMessage: 'Repair',
	},
	start: {
		id: 'instance.action.start',
		defaultMessage: 'Start',
	},
	kill: {
		id: 'instance.action.kill',
		defaultMessage: 'Kill',
	},
	localServerStarting: {
		id: 'instance.local-server.state.starting',
		defaultMessage: 'Starting',
	},
	localServerRunning: {
		id: 'instance.local-server.state.running',
		defaultMessage: 'Running',
	},
	localServerStopping: {
		id: 'instance.local-server.state.stopping',
		defaultMessage: 'Stopping',
	},
	localServerStopped: {
		id: 'instance.local-server.state.stopped',
		defaultMessage: 'Stopped',
	},
	localServerCrashed: {
		id: 'instance.local-server.state.crashed',
		defaultMessage: '{hasExitCode, select, true {Crashed (exit code {exitCode})} other {Crashed}}',
	},
	lockedPlayTooltip: {
		id: 'instance.locked.play-tooltip',
		defaultMessage: 'This instance has been locked',
	},
	starting: {
		id: 'instance.action.starting',
		defaultMessage: 'Starting...',
	},
	stopping: {
		id: 'instance.action.stopping',
		defaultMessage: 'Stopping...',
	},
})

const props = withDefaults(
	defineProps<{
		instance: GameInstance
		iconSrc?: string | null
		isServerInstance?: boolean
		showInstancePlayTime?: boolean
		timePlayed?: number
		playing?: boolean
		loading?: boolean
		stopping?: boolean
		loadingServerPing?: boolean
		playersOnline?: number
		hostingStatus?: SharedInstances.Instances.v1.OnlineStatus
		statusOnline?: boolean
		ping?: number
		minecraftServer?: Labrinth.Projects.v3.Project['minecraft_server']
		isLocalServer?: boolean
		localServerState?: LocalServerState
		localServerExitCode?: number | null
		browseTransition: RouteLinkTransition
	}>(),
	{
		iconSrc: null,
		isServerInstance: false,
		showInstancePlayTime: false,
		timePlayed: 0,
		playing: false,
		loading: false,
		stopping: false,
		loadingServerPing: false,
		playersOnline: undefined,
		statusOnline: false,
		hostingStatus: undefined,
		ping: undefined,
		minecraftServer: undefined,
		isLocalServer: false,
		localServerState: 'stopped',
		localServerExitCode: null,
	},
)

const emit = defineEmits<{
	repair: []
	stop: []
	kill: []
	play: []
	playServer: []
	settings: []
	openFolder: []
	export: []
	report: [event?: MouseEvent]
}>()

const installingStages = ['installing', 'pack_installing', 'minecraft_installing']

const { formatMessage } = useVIntl()
const {
	getDuplicateOption,
	getDuplicateAsServerOption,
	getCreateShortcutOption,
	getOpenFolderOption,
	getEditIconOption,
} = useInstanceMenu()

const browseHeading = computed(() =>
	formatMessage(
		instanceBrowseHeadingMessage(props.browseTransition.route?.query.from === 'worlds'),
	),
)

const isInstalling = computed(() => installingStages.includes(props.instance.install_stage))

const playtimeLabel = computed(() => formatPlaytime(props.timePlayed, formatMessage))
const localServerStatusLabel = computed(() => {
	switch (props.localServerState) {
		case 'starting':
			return formatMessage(messages.localServerStarting)
		case 'running':
			return formatMessage(messages.localServerRunning)
		case 'stopping':
			return formatMessage(messages.localServerStopping)
		case 'crashed':
			return formatMessage(messages.localServerCrashed, {
				hasExitCode: String(props.localServerExitCode != null),
				exitCode: props.localServerExitCode ?? 0,
			})
		default:
			return formatMessage(messages.localServerStopped)
	}
})
const serverPlayOptions = computed<ButtonMenuOption[]>(() => [
	{
		id: 'launch_instance',
		label: formatMessage(messages.launchInstance),
		icon: PlayIcon,
		action: () => emit('play'),
	},
])
const moreActions = computed<ButtonMenuOption[]>(() => {
	const actions: ButtonMenuOption[] = [
		getOpenFolderOption(props.instance.id, () => emit('openFolder')),
		getEditIconOption(props.instance),
		getDuplicateOption(props.instance),
		getDuplicateAsServerOption(props.instance),
	]

	if (!props.instance.quarantined && !props.isLocalServer) {
		actions.push({
			id: 'export-mrpack',
			label: formatMessage(messages.exportModpack),
			icon: PackageIcon,
			action: () => emit('export'),
		})
	}

	actions.push(getCreateShortcutOption(props.instance))

	if (props.isLocalServer && props.localServerState !== 'stopping' && props.playing) {
		actions.push(
			{ type: 'divider' },
			{
				id: 'kill-local-server',
				label: formatMessage(messages.kill),
				icon: SkullIcon,
				tone: 'red',
				action: () => emit('kill'),
			},
		)
	}

	if (props.instance.shared_instance?.role === 'member') {
		actions.push(
			{ type: 'divider' },
			{
				id: 'report-shared-instance',
				label: formatMessage(commonMessages.reportButton),
				icon: ReportIcon,
				tone: 'red',
				action: (event) => emit('report', event),
			},
		)
	}

	return actions
})
</script>
