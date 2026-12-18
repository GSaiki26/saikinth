CREATE TABLE local_modpacks (
	id TEXT NOT NULL,
	name TEXT NOT NULL,
	source_instance_id TEXT NULL,
	latest_revision INTEGER NOT NULL,

	created INTEGER NOT NULL,
	modified INTEGER NOT NULL,

	PRIMARY KEY (id),
	FOREIGN KEY (source_instance_id) REFERENCES instances(id) ON DELETE SET NULL
);

CREATE INDEX local_modpacks_source_instance_id
	ON local_modpacks(source_instance_id);

CREATE TABLE local_modpack_revisions (
	local_modpack_id TEXT NOT NULL,
	revision INTEGER NOT NULL,
	version_number TEXT NOT NULL,
	blob_sha512 TEXT NOT NULL,

	game_version TEXT NOT NULL,
	loader TEXT NOT NULL,
	loader_version TEXT NULL,

	created INTEGER NOT NULL,

	PRIMARY KEY (local_modpack_id, revision),
	FOREIGN KEY (local_modpack_id) REFERENCES local_modpacks(id) ON DELETE CASCADE,
	FOREIGN KEY (blob_sha512) REFERENCES store_blobs(sha512) ON DELETE RESTRICT
);

CREATE TABLE instance_modpack_layers (
	id TEXT NOT NULL,
	instance_id TEXT NOT NULL,
	position INTEGER NOT NULL CHECK (position >= 0),
	source_type TEXT NOT NULL CHECK (source_type IN ('modrinth', 'local', 'file')),

	modrinth_project_id TEXT NULL,
	modrinth_version_id TEXT NULL,
	local_modpack_id TEXT NULL,
	local_revision INTEGER NULL,

	name TEXT NOT NULL,
	version_number TEXT NULL,
	filename TEXT NULL,

	follow_updates INTEGER NOT NULL DEFAULT 1,
	sync_status TEXT NOT NULL DEFAULT 'up_to_date' CHECK (
		sync_status IN ('up_to_date', 'update_available', 'pending', 'applying', 'needs_attention', 'error')
	),
	latest_available TEXT NULL,
	declarations_complete INTEGER NOT NULL DEFAULT 1,
	declarations_attempts INTEGER NOT NULL DEFAULT 0,
	declarations_failed_at INTEGER NULL,

	checked_at INTEGER NULL,
	applied_at INTEGER NOT NULL,

	PRIMARY KEY (id),
	UNIQUE (instance_id, position),
	FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE,
	FOREIGN KEY (local_modpack_id) REFERENCES local_modpacks(id) ON DELETE SET NULL
);

CREATE INDEX instance_modpack_layers_local_modpack_id
	ON instance_modpack_layers(local_modpack_id);
CREATE INDEX instance_modpack_layers_declarations_complete
	ON instance_modpack_layers(declarations_complete);

CREATE TABLE instance_modpack_layer_files (
	layer_id TEXT NOT NULL,
	relative_path TEXT NOT NULL,
	kind TEXT NOT NULL CHECK (kind IN ('content', 'override')),

	sha1 TEXT NOT NULL,
	sha512 TEXT NULL,
	project_id TEXT NULL,
	version_id TEXT NULL,
	side_unsupported INTEGER NOT NULL DEFAULT 0,

	PRIMARY KEY (layer_id, relative_path),
	FOREIGN KEY (layer_id) REFERENCES instance_modpack_layers(id) ON DELETE CASCADE
);

CREATE INDEX instance_modpack_layer_files_project
	ON instance_modpack_layer_files(project_id);

CREATE TABLE instance_modpack_resolutions (
	instance_id TEXT NOT NULL,
	project_id TEXT NOT NULL,
	version_id TEXT NOT NULL,
	decided_by TEXT NOT NULL CHECK (decided_by IN ('auto', 'user')),
	inputs_key TEXT NOT NULL,

	PRIMARY KEY (instance_id, project_id),
	FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
);

-- Modpack links from before layers existed become layer 0. Their overrides are unknown until the pack is read again.
INSERT INTO instance_modpack_layers (
	id,
	instance_id,
	position,
	source_type,
	modrinth_project_id,
	modrinth_version_id,
	name,
	version_number,
	filename,
	declarations_complete,
	applied_at
)
SELECT
	'modpack-layer:' || lower(
		hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-'
		|| hex(randomblob(2)) || '-' || hex(randomblob(2)) || '-'
		|| hex(randomblob(6))
	),
	instance_links.instance_id,
	0,
	CASE instance_links.link_kind
		WHEN 'modrinth_modpack' THEN 'modrinth'
		ELSE 'file'
	END,
	instance_links.modrinth_project_id,
	instance_links.modrinth_version_id,
	COALESCE(instance_links.imported_name, instances.name),
	instance_links.imported_version_number,
	instance_links.imported_filename,
	0,
	instances.modified
FROM instance_links
INNER JOIN instances ON instances.id = instance_links.instance_id
WHERE instance_links.link_kind IN ('modrinth_modpack', 'imported_modpack');

INSERT OR IGNORE INTO instance_modpack_layer_files (
	layer_id,
	relative_path,
	kind,
	sha1,
	project_id,
	version_id
)
SELECT
	layer.id,
	CASE
		WHEN file.relative_path LIKE '%.disabled'
			THEN substr(file.relative_path, 1, length(file.relative_path) - 9)
		ELSE file.relative_path
	END,
	'content',
	file.sha1,
	entry.project_id,
	entry.version_id
FROM instance_modpack_layers layer
INNER JOIN instances ON instances.id = layer.instance_id
INNER JOIN instance_content_entries entry
	ON entry.content_set_id = instances.applied_content_set_id
	AND entry.source_kind = CASE layer.source_type
		WHEN 'modrinth' THEN 'modrinth_modpack'
		ELSE 'imported_modpack'
	END
INNER JOIN instance_files file ON file.id = entry.file_id;
