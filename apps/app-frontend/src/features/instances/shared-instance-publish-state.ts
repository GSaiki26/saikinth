import { useDebugLogger } from '@modrinth/ui'

import { get_shared_instance_publish_preview } from '@/helpers/instance'
import type { GameInstance } from '@/helpers/types'

const debug = useDebugLogger('SharedInstance:PublishState')

/**
 * Recomputes whether an owned shared instance has unpublished changes. The backend stores the
 * result and emits an instance edit, which refreshes the "publish changes" notice. Failures are
 * only logged: the notice is recalculated on the next preview anyway.
 */
export async function reconcileSharedInstancePublishState(
	instance: Pick<GameInstance, 'id' | 'shared_instance'>,
): Promise<void> {
	if (instance.shared_instance?.role !== 'owner') return
	await get_shared_instance_publish_preview(instance.id).catch((error) => {
		debug('Failed to reconcile shared instance publish state', { error })
	})
}
