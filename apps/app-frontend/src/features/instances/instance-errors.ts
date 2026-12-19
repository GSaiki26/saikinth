import { defineMessages, type MessageDescriptor } from '@modrinth/ui'

/** Backend error codes about an instance's state that mean the same for every command. */
export const INSTANCE_ERROR_CODES = {
	running: 'instance_running',
} as const

const messages = defineMessages({
	running: {
		id: 'instance.error.running',
		defaultMessage: 'Stop the instance, then try again.',
	},
})

const ERROR_MESSAGES: Record<string, MessageDescriptor> = {
	[INSTANCE_ERROR_CODES.running]: messages.running,
}

/** Message replacing the backend text of an instance error code, or `undefined` for other codes. */
export function instanceErrorMessage(code: string | null): MessageDescriptor | undefined {
	return code ? ERROR_MESSAGES[code] : undefined
}
