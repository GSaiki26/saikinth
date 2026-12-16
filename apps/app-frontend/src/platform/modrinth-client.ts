import {
	AuthFeature,
	NodeAuthFeature,
	nodeAuthState,
	PanelVersionFeature,
	TauriModrinthClient,
	VerboseLoggingFeature,
} from '@modrinth/api-client'
import { getVersion } from '@tauri-apps/api/app'
import { platform } from '@tauri-apps/plugin-os'

import { config } from '@/config'
import { get as getCreds } from '@/helpers/mr_auth'
import { createLocalFileUploader } from '@/platform/adapters/local-file-upload'

/** Matches the Rust launcher's User-Agent: `Saikinth/<version> (<os>; <repository>)`. */
const REPOSITORY_URL = 'https://github.com/GSaiki26/saikinth'

export function createAppClient(): TauriModrinthClient {
	const appVersion = getVersion()

	return new TauriModrinthClient({
		userAgent: async () => `Saikinth/${await appVersion} (${platform()}; ${REPOSITORY_URL})`,
		labrinthBaseUrl: config.labrinthBaseUrl,
		archonBaseUrl: config.archonBaseUrl,
		sharedInstancesBaseUrl: config.sharedInstancesBaseUrl,
		localFileUploader: createLocalFileUploader(),
		features: [
			new NodeAuthFeature({
				getAuth: () => nodeAuthState.getAuth?.() ?? null,
				refreshAuth: async () => {
					if (nodeAuthState.refreshAuth) {
						await nodeAuthState.refreshAuth()
					}
				},
			}),
			new AuthFeature({
				token: async () => (await getCreds())?.session,
			}),
			new PanelVersionFeature(),
			new VerboseLoggingFeature(),
		],
	})
}
