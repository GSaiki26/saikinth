import {
	AbstractWebNotificationManager,
	type NotificationPanelLocation,
	useVIntl,
	type VIntlFormatters,
	type WebNotification,
} from '@modrinth/ui'
import { type Ref, ref } from 'vue'

import { instanceErrorMessage } from '@/features/instances/instance-errors'
import { getAppLibErrorCode } from '@/features/local-servers/local-server'

/** Create during component setup: it reads the i18n context to localize known error codes. */
export class AppNotificationManager extends AbstractWebNotificationManager {
	private readonly state: Ref<WebNotification[]>
	private readonly locationState: Ref<NotificationPanelLocation>
	private readonly formatMessage: VIntlFormatters['formatMessage']
	private readonly notifyError = this.handleError

	public constructor() {
		super()
		this.state = ref<WebNotification[]>([])
		this.locationState = ref<NotificationPanelLocation>('right')
		this.formatMessage = useVIntl().formatMessage
	}

	/** Shows app-lib errors whose code has a localized message with that message. */
	handleError = (error: Error): void => {
		const descriptor = instanceErrorMessage(getAppLibErrorCode(error))
		this.notifyError(descriptor ? new Error(this.formatMessage(descriptor)) : error)
	}

	public getNotificationLocation(): NotificationPanelLocation {
		return this.locationState.value
	}

	public setNotificationLocation(location: NotificationPanelLocation): void {
		this.locationState.value = location
	}

	public getNotifications(): WebNotification[] {
		return this.state.value
	}

	protected addNotificationToStorage(notification: WebNotification): void {
		this.state.value.push(notification)
	}

	protected removeNotificationFromStorage(id: string | number): void {
		const index = this.state.value.findIndex((n) => n.id === id)
		if (index > -1) {
			this.state.value.splice(index, 1)
		}
	}

	protected removeNotificationFromStorageByIndex(index: number): void {
		this.state.value.splice(index, 1)
	}

	protected clearAllNotificationsFromStorage(): void {
		this.state.value.splice(0)
	}
}
