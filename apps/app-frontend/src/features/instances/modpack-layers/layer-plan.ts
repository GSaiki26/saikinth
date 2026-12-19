import { defineMessages, type MessageDescriptor } from '@modrinth/ui'

import type { ConflictChoice, PackLayerPlan } from '@/platform/app-lib/modpack-layers/types'

import { MODPACK_LAYER_ERROR_CODES } from './modpack-layer'

/** Picked option index per conflict index of a plan. */
export type ConflictSelections = Record<number, number>

const errorMessages = defineMessages({
	incompatible: {
		id: 'app.modpack-layers.import-modal.error.incompatible',
		defaultMessage: 'The modpack is for a different game version or loader than this instance.',
	},
	selfImport: {
		id: 'app.modpack-layers.import-modal.error.self-import',
		defaultMessage: 'A modpack can’t be imported into the instance it was exported from.',
	},
	notAllowed: {
		id: 'app.modpack-layers.import-modal.error.not-allowed',
		defaultMessage:
			'Modpacks can’t be added to this instance because its content is managed by a server or a shared instance.',
	},
	conflictUnresolved: {
		id: 'app.modpack-layers.import-modal.error.conflict-unresolved',
		defaultMessage: 'Choose a version for every conflict before importing.',
	},
	localModpackUsersChanged: {
		id: 'app.modpack-layers.local-modpacks.delete.error.users-changed',
		defaultMessage: 'The list of instances using this changed. Check it and confirm again.',
	},
	localModpackDeleteIncomplete: {
		id: 'app.modpack-layers.local-modpacks.delete.error.incomplete',
		defaultMessage: 'The modpack was removed from only some of its instances',
	},
})

const ERROR_MESSAGES: Record<string, MessageDescriptor> = {
	[MODPACK_LAYER_ERROR_CODES.incompatible]: errorMessages.incompatible,
	[MODPACK_LAYER_ERROR_CODES.selfImport]: errorMessages.selfImport,
	[MODPACK_LAYER_ERROR_CODES.notAllowed]: errorMessages.notAllowed,
	[MODPACK_LAYER_ERROR_CODES.conflictUnresolved]: errorMessages.conflictUnresolved,
	[MODPACK_LAYER_ERROR_CODES.localModpackUsersChanged]: errorMessages.localModpackUsersChanged,
	[MODPACK_LAYER_ERROR_CODES.localModpackDeleteIncomplete]:
		errorMessages.localModpackDeleteIncomplete,
}

/** Message for a modpack layer error code shown inline, or `undefined` for other errors. */
export function modpackLayerErrorMessage(code: string | null): MessageDescriptor | undefined {
	return code ? ERROR_MESSAGES[code] : undefined
}

/** Whether every conflict of a plan has a picked option. */
export function allConflictsChosen(plan: PackLayerPlan, selections: ConflictSelections): boolean {
	return plan.conflicts.every((_, index) => selections[index] !== undefined)
}

/**
 * The choices to send with a plan. A project conflict is settled by a version, a path conflict by
 * the layer whose file wins.
 */
export function buildConflictChoices(
	plan: PackLayerPlan,
	selections: ConflictSelections,
): ConflictChoice[] {
	return plan.conflicts.flatMap((conflict, index) => {
		const option = conflict.options[selections[index] ?? -1]
		if (!option) return []
		const choice: ConflictChoice = { projectId: conflict.projectId, path: conflict.path }
		if (conflict.projectId) {
			if (!option.versionId) return []
			choice.versionId = option.versionId
		} else {
			choice.layerId = option.layerId
		}
		return [choice]
	})
}
