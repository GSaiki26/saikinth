/** Normalizes a rejection to an `Error`, keeping the app-lib error `code` when there is one. */
export function toError(error: unknown) {
	if (error instanceof Error) return error
	if (typeof error === 'string') return new Error(error)
	if (error && typeof error === 'object') {
		const record = error as Record<string, unknown>
		const message = record.message ?? record.error
		const normalized = new Error(typeof message === 'string' ? message : JSON.stringify(error))
		return typeof record.code === 'string'
			? Object.assign(normalized, { code: record.code })
			: normalized
	}
	return new Error(String(error))
}
