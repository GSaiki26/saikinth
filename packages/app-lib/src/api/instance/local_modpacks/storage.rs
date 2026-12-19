//! SQLite rows and queries for local modpacks and their revisions.

use chrono::Utc;
use sqlx::{Executor, Sqlite, SqlitePool, Transaction};

/// A modpack published from an instance and managed by the app.
#[derive(Clone, Debug)]
pub(crate) struct LocalModpack {
    pub id: String,
    pub name: String,
    pub source_instance_id: Option<String>,
    pub latest_revision: i64,
    /// Number the next published revision gets. Only ever grows, so a
    /// deleted revision's number is never reused (archives are recognized
    /// by pack id, revision and hash).
    pub next_revision: i64,
}

/// One published revision of a local modpack.
#[derive(Clone, Debug)]
pub(crate) struct LocalModpackRevision {
    pub revision: i64,
    pub version_number: String,
    pub blob_sha512: String,
}

/// A local modpack with what its latest revision targets.
#[derive(Clone, Debug)]
pub(crate) struct LocalModpackListing {
    pub id: String,
    pub name: String,
    pub latest_revision: i64,
    pub source_instance_id: Option<String>,
    pub game_version: String,
    pub loader: String,
}

/// A revision with what it targets, as listed for review.
#[derive(Clone, Debug)]
pub(crate) struct RevisionListing {
    pub revision: i64,
    pub version_number: String,
    pub game_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub created: i64,
}

/// A modpack layer applied from a local modpack.
#[derive(Clone, Debug)]
pub(crate) struct LayerUser {
    pub layer_id: String,
    pub instance_id: String,
    pub instance_name: String,
    pub revision: Option<i64>,
}

/// A revision to record.
pub(crate) struct NewRevision<'a> {
    pub local_modpack_id: &'a str,
    pub revision: i64,
    pub version_number: &'a str,
    pub blob_sha512: &'a str,
    pub game_version: &'a str,
    pub loader: &'a str,
    pub loader_version: Option<&'a str>,
}

/// The local modpack with `id`, if it exists.
pub(crate) async fn get_local_modpack<'e, E>(
    id: &str,
    exec: E,
) -> crate::Result<Option<LocalModpack>>
where
    E: Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query!(
        "
		SELECT id, name, source_instance_id, latest_revision, next_revision
		FROM local_modpacks
		WHERE id = ?
		",
        id,
    )
    .fetch_optional(exec)
    .await?;

    Ok(row.map(|row| LocalModpack {
        id: row.id,
        name: row.name,
        source_instance_id: row.source_instance_id,
        latest_revision: row.latest_revision,
        next_revision: row.next_revision,
    }))
}

/// One revision of a local modpack, if it exists.
pub(crate) async fn get_revision<'e, E>(
    local_modpack_id: &str,
    revision: i64,
    exec: E,
) -> crate::Result<Option<LocalModpackRevision>>
where
    E: Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query!(
        "
		SELECT revision, version_number, blob_sha512
		FROM local_modpack_revisions
		WHERE local_modpack_id = ? AND revision = ?
		",
        local_modpack_id,
        revision,
    )
    .fetch_optional(exec)
    .await?;

    Ok(row.map(|row| LocalModpackRevision {
        revision: row.revision,
        version_number: row.version_number,
        blob_sha512: row.blob_sha512,
    }))
}

/// Every local modpack with its latest revision, by name.
pub(crate) async fn list_local_modpacks(
    pool: &SqlitePool,
) -> crate::Result<Vec<LocalModpackListing>> {
    let rows = sqlx::query!(
        "
		SELECT
			pack.id,
			pack.name,
			pack.latest_revision,
			pack.source_instance_id,
			revision.game_version,
			revision.loader
		FROM local_modpacks pack
		INNER JOIN local_modpack_revisions revision
			ON revision.local_modpack_id = pack.id
			AND revision.revision = pack.latest_revision
		ORDER BY pack.name COLLATE NOCASE, pack.id
		",
    )
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| LocalModpackListing {
            id: row.id,
            name: row.name,
            latest_revision: row.latest_revision,
            source_instance_id: row.source_instance_id,
            game_version: row.game_version,
            loader: row.loader,
        })
        .collect())
}

/// Records a new local modpack at revision 1, published from
/// `source_instance_id` with the export `selection` (JSON).
pub(crate) async fn insert_local_modpack(
    id: &str,
    name: &str,
    source_instance_id: &str,
    selection: &str,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    let now = Utc::now().timestamp();
    sqlx::query!(
        "
		INSERT INTO local_modpacks (
			id,
			name,
			source_instance_id,
			latest_revision,
			next_revision,
			last_selection,
			created,
			modified
		)
		VALUES (?, ?, ?, 1, 2, ?, ?, ?)
		",
        id,
        name,
        source_instance_id,
        selection,
        now,
        now,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Moves a local modpack to `revision` and records the export
/// `selection` (JSON), unless another revision was published since
/// `previous_next` (the pack's `next_revision`) was read. Returns whether
/// it moved.
pub(crate) async fn advance_local_modpack(
    id: &str,
    name: &str,
    previous_next: i64,
    revision: i64,
    selection: &str,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<bool> {
    let now = Utc::now().timestamp();
    let next_revision = revision + 1;
    let updated = sqlx::query!(
        "
		UPDATE local_modpacks
		SET
			name = ?,
			latest_revision = ?,
			next_revision = ?,
			last_selection = ?,
			modified = ?
		WHERE id = ? AND next_revision = ?
		",
        name,
        revision,
        next_revision,
        selection,
        now,
        id,
        previous_next,
    )
    .execute(&mut **tx)
    .await?
    .rows_affected();

    Ok(updated > 0)
}

/// Records a published revision.
pub(crate) async fn insert_revision(
    revision: &NewRevision<'_>,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    let now = Utc::now().timestamp();
    sqlx::query!(
        "
		INSERT INTO local_modpack_revisions (
			local_modpack_id,
			revision,
			version_number,
			blob_sha512,
			game_version,
			loader,
			loader_version,
			created
		)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?)
		",
        revision.local_modpack_id,
        revision.revision,
        revision.version_number,
        revision.blob_sha512,
        revision.game_version,
        revision.loader,
        revision.loader_version,
        now,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Marks every followed layer on an older revision of the pack as having an
/// update. Returns how many layers were marked.
pub(crate) async fn mark_layers_outdated(
    local_modpack_id: &str,
    revision: i64,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<u64> {
    let latest_available = revision.to_string();
    let updated = sqlx::query!(
        "
		UPDATE instance_modpack_layers
		SET sync_status = 'update_available', latest_available = ?
		WHERE local_modpack_id = ?
			AND follow_updates = 1
			AND (local_revision IS NULL OR local_revision < ?)
		",
        latest_available,
        local_modpack_id,
        revision,
    )
    .execute(&mut **tx)
    .await?
    .rows_affected();

    Ok(updated)
}

/// The export selection (JSON) recorded by the pack's last publish:
/// `None` when the pack doesn't exist, `Some(None)` when nothing was
/// recorded yet.
pub(crate) async fn get_last_selection<'e, E>(
    id: &str,
    exec: E,
) -> crate::Result<Option<Option<String>>>
where
    E: Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query!(
        "
		SELECT last_selection
		FROM local_modpacks
		WHERE id = ?
		",
        id,
    )
    .fetch_optional(exec)
    .await?;

    Ok(row.map(|row| row.last_selection))
}

/// Every revision of a local modpack, newest first.
pub(crate) async fn list_revisions<'e, E>(
    local_modpack_id: &str,
    exec: E,
) -> crate::Result<Vec<RevisionListing>>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows = sqlx::query!(
        "
		SELECT
			revision,
			version_number,
			game_version,
			loader,
			loader_version,
			created
		FROM local_modpack_revisions
		WHERE local_modpack_id = ?
		ORDER BY revision DESC
		",
        local_modpack_id,
    )
    .fetch_all(exec)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| RevisionListing {
            revision: row.revision,
            version_number: row.version_number,
            game_version: row.game_version,
            loader: row.loader,
            loader_version: row.loader_version,
            created: row.created,
        })
        .collect())
}

/// Layers applied from a local modpack: on `revision`, or on any revision
/// of the pack when `None`. By instance name.
pub(crate) async fn list_layer_users<'e, E>(
    local_modpack_id: &str,
    revision: Option<i64>,
    exec: E,
) -> crate::Result<Vec<LayerUser>>
where
    E: Executor<'e, Database = Sqlite>,
{
    let rows = sqlx::query!(
        "
		SELECT
			layer.id AS layer_id,
			layer.instance_id,
			instance.name AS instance_name,
			layer.local_revision
		FROM instance_modpack_layers layer
		INNER JOIN instances instance ON instance.id = layer.instance_id
		WHERE layer.local_modpack_id = ?
			AND (? IS NULL OR layer.local_revision = ?)
		ORDER BY instance.name COLLATE NOCASE, layer.instance_id, layer.position
		",
        local_modpack_id,
        revision,
        revision,
    )
    .fetch_all(exec)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| LayerUser {
            layer_id: row.layer_id,
            instance_id: row.instance_id,
            instance_name: row.instance_name,
            revision: row.local_revision,
        })
        .collect())
}

/// How many layers are applied from a local modpack: on `revision`, or on
/// any revision of the pack when `None`.
pub(crate) async fn count_layer_users(
    local_modpack_id: &str,
    revision: Option<i64>,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<i64> {
    Ok(sqlx::query_scalar!(
        "
		SELECT COUNT(*)
		FROM instance_modpack_layers
		WHERE local_modpack_id = ?
			AND (? IS NULL OR local_revision = ?)
		",
        local_modpack_id,
        revision,
        revision,
    )
    .fetch_one(&mut **tx)
    .await?)
}

/// Deletes one revision row. Returns whether it existed.
pub(crate) async fn delete_revision(
    local_modpack_id: &str,
    revision: i64,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<bool> {
    let deleted = sqlx::query!(
        "
		DELETE FROM local_modpack_revisions
		WHERE local_modpack_id = ? AND revision = ?
		",
        local_modpack_id,
        revision,
    )
    .execute(&mut **tx)
    .await?
    .rows_affected();

    Ok(deleted > 0)
}

/// The highest remaining revision of a local modpack.
pub(crate) async fn highest_revision(
    local_modpack_id: &str,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<Option<i64>> {
    Ok(sqlx::query_scalar!(
        r#"
		SELECT MAX(revision) AS "revision: i64"
		FROM local_modpack_revisions
		WHERE local_modpack_id = ?
		"#,
        local_modpack_id,
    )
    .fetch_one(&mut **tx)
    .await?)
}

/// Points a local modpack at `revision` as its latest, leaving
/// `next_revision` alone.
pub(crate) async fn set_latest_revision(
    local_modpack_id: &str,
    revision: i64,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<()> {
    let now = Utc::now().timestamp();
    sqlx::query!(
        "
		UPDATE local_modpacks
		SET latest_revision = ?, modified = ?
		WHERE id = ?
		",
        revision,
        now,
        local_modpack_id,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Deletes a local modpack; its revision rows go with it. Returns whether
/// it existed.
pub(crate) async fn delete_local_modpack(
    id: &str,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<bool> {
    let deleted = sqlx::query!("DELETE FROM local_modpacks WHERE id = ?", id)
        .execute(&mut **tx)
        .await?
        .rows_affected();

    Ok(deleted > 0)
}

/// Recomputes the update status of every followed layer of the pack
/// against `latest`, the way an update check would: layers on an older
/// revision get `update_available`, the others `up_to_date`. Layers whose
/// status an update check leaves alone (`needs_attention`, …) are skipped.
/// Returns the instances whose layers changed.
pub(crate) async fn refresh_followers(
    local_modpack_id: &str,
    latest: i64,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<Vec<String>> {
    let latest_available = latest.to_string();
    let mut instance_ids = sqlx::query_scalar!(
        "
		UPDATE instance_modpack_layers
		SET
			sync_status = CASE
				WHEN local_revision IS NULL OR local_revision < ?
				THEN 'update_available'
				ELSE 'up_to_date'
			END,
			latest_available = CASE
				WHEN local_revision IS NULL OR local_revision < ?
				THEN ?
				ELSE NULL
			END
		WHERE local_modpack_id = ?
			AND follow_updates = 1
			AND sync_status IN ('up_to_date', 'update_available')
		RETURNING instance_id
		",
        latest,
        latest,
        latest_available,
        local_modpack_id,
    )
    .fetch_all(&mut **tx)
    .await?;
    instance_ids.sort_unstable();
    instance_ids.dedup();

    Ok(instance_ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::instance::modpack_layers::test_support::{
        insert_instance, memory_pool,
    };
    use crate::state::{InstanceKind, InstanceLink};

    const SOURCE: &str = "local:source";
    const SELECTION: &str = r#"{"included":["mods"],"excluded":[]}"#;

    async fn publish(pool: &SqlitePool, revision: i64, sha512: &str) {
        sqlx::query("INSERT INTO store_blobs (sha512, size, modified_as) VALUES (?, 1, 0)")
            .bind(sha512)
            .execute(pool)
            .await
            .unwrap();
        let mut tx = pool.begin().await.unwrap();
        if revision == 1 {
            insert_local_modpack("pack", "Pack", SOURCE, SELECTION, &mut tx)
                .await
                .unwrap();
        } else {
            assert!(
                advance_local_modpack(
                    "pack", "Pack v2", revision, revision, SELECTION, &mut tx
                )
                .await
                .unwrap()
            );
        }
        insert_revision(
            &NewRevision {
                local_modpack_id: "pack",
                revision,
                version_number: "1.0",
                blob_sha512: sha512,
                game_version: "1.21.1",
                loader: "fabric",
                loader_version: Some("0.16.9"),
            },
            &mut tx,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    async fn insert_local_layer(
        pool: &SqlitePool,
        id: &str,
        instance_id: &str,
        revision: Option<i64>,
        follow: bool,
    ) {
        sqlx::query(
            "INSERT INTO instance_modpack_layers (id, instance_id, position, source_type, local_modpack_id, local_revision, name, follow_updates, applied_at)
			VALUES (?, ?, 1, 'local', 'pack', ?, 'Pack', ?, 0)",
        )
        .bind(id)
        .bind(instance_id)
        .bind(revision)
        .bind(follow)
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn revisions_advance_one_at_a_time() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            SOURCE,
            InstanceKind::Client,
            &InstanceLink::Unmanaged,
        )
        .await;
        publish(&pool, 1, "sha-1").await;
        let pack = get_local_modpack("pack", &pool).await.unwrap().unwrap();
        assert_eq!(pack.latest_revision, 1);
        assert_eq!(pack.source_instance_id.as_deref(), Some(SOURCE));

        publish(&pool, 2, "sha-2").await;
        let pack = get_local_modpack("pack", &pool).await.unwrap().unwrap();
        assert_eq!(pack.latest_revision, 2);
        assert_eq!(pack.name, "Pack v2");
        assert_eq!(
            get_revision("pack", 1, &pool)
                .await
                .unwrap()
                .unwrap()
                .blob_sha512,
            "sha-1"
        );
        assert!(get_revision("pack", 3, &pool).await.unwrap().is_none());

        let mut tx = pool.begin().await.unwrap();
        assert!(
            !advance_local_modpack("pack", "Stale", 2, 2, SELECTION, &mut tx)
                .await
                .unwrap(),
            "a publish based on an old revision is refused"
        );
        tx.rollback().await.unwrap();

        let listed = list_local_modpacks(&pool).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].latest_revision, 2);
        assert_eq!(listed[0].game_version, "1.21.1");
        assert_eq!(listed[0].loader, "fabric");
    }

    #[tokio::test]
    async fn followers_of_older_revisions_are_marked() {
        let pool = memory_pool().await;
        for id in [SOURCE, "local:a", "local:b", "local:c", "local:d"] {
            insert_instance(
                &pool,
                id,
                InstanceKind::Client,
                &InstanceLink::Unmanaged,
            )
            .await;
        }
        publish(&pool, 1, "sha-1").await;
        insert_local_layer(
            &pool,
            "modpack-layer:old",
            "local:a",
            Some(1),
            true,
        )
        .await;
        insert_local_layer(
            &pool,
            "modpack-layer:current",
            "local:b",
            Some(2),
            true,
        )
        .await;
        insert_local_layer(
            &pool,
            "modpack-layer:unfollowed",
            "local:c",
            Some(1),
            false,
        )
        .await;
        insert_local_layer(
            &pool,
            "modpack-layer:unknown",
            "local:d",
            None,
            true,
        )
        .await;

        let mut tx = pool.begin().await.unwrap();
        assert_eq!(mark_layers_outdated("pack", 2, &mut tx).await.unwrap(), 2);
        tx.commit().await.unwrap();
        let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
            "SELECT id, sync_status, latest_available FROM instance_modpack_layers ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let rows = rows
            .iter()
            .map(|(id, status, latest)| {
                (id.as_str(), status.as_str(), latest.as_deref())
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                ("modpack-layer:current", "up_to_date", None),
                ("modpack-layer:old", "update_available", Some("2")),
                ("modpack-layer:unfollowed", "up_to_date", None),
                ("modpack-layer:unknown", "update_available", Some("2")),
            ]
        );
    }

    #[tokio::test]
    async fn deleting_the_source_instance_keeps_the_pack() {
        let pool = memory_pool().await;
        insert_instance(
            &pool,
            SOURCE,
            InstanceKind::Client,
            &InstanceLink::Unmanaged,
        )
        .await;
        publish(&pool, 1, "sha-1").await;
        sqlx::query("DELETE FROM instances WHERE id = ?")
            .bind(SOURCE)
            .execute(&pool)
            .await
            .unwrap();
        let pack = get_local_modpack("pack", &pool).await.unwrap().unwrap();
        assert_eq!(pack.source_instance_id, None);
    }

    async fn insert_instances(pool: &SqlitePool, ids: &[&str]) {
        for id in ids {
            insert_instance(
                pool,
                id,
                InstanceKind::Client,
                &InstanceLink::Unmanaged,
            )
            .await;
        }
    }

    async fn layer_states(
        pool: &SqlitePool,
    ) -> Vec<(String, String, Option<String>)> {
        sqlx::query_as(
            "SELECT id, sync_status, latest_available FROM instance_modpack_layers ORDER BY id",
        )
        .fetch_all(pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn revisions_are_listed_newest_first_with_their_users() {
        let pool = memory_pool().await;
        insert_instances(&pool, &[SOURCE, "local:a", "local:b"]).await;
        publish(&pool, 1, "sha-1").await;
        publish(&pool, 2, "sha-2").await;
        publish(&pool, 3, "sha-3").await;
        insert_local_layer(&pool, "modpack-layer:a", "local:a", Some(1), true)
            .await;
        insert_local_layer(&pool, "modpack-layer:b", "local:b", Some(3), true)
            .await;

        let revisions = list_revisions("pack", &pool).await.unwrap();
        assert_eq!(
            revisions.iter().map(|r| r.revision).collect::<Vec<_>>(),
            [3, 2, 1]
        );
        assert_eq!(revisions[0].game_version, "1.21.1");
        assert_eq!(revisions[0].loader_version.as_deref(), Some("0.16.9"));
        assert!(list_revisions("missing", &pool).await.unwrap().is_empty());

        let on_one = list_layer_users("pack", Some(1), &pool).await.unwrap();
        assert_eq!(on_one.len(), 1);
        assert_eq!(on_one[0].layer_id, "modpack-layer:a");
        assert_eq!(on_one[0].instance_id, "local:a");
        assert_eq!(on_one[0].instance_name, "Test instance");
        assert_eq!(on_one[0].revision, Some(1));
        assert!(
            list_layer_users("pack", Some(2), &pool)
                .await
                .unwrap()
                .is_empty()
        );
        let all = list_layer_users("pack", None, &pool).await.unwrap();
        assert_eq!(
            all.iter().map(|u| u.layer_id.as_str()).collect::<Vec<_>>(),
            ["modpack-layer:a", "modpack-layer:b"]
        );

        let mut tx = pool.begin().await.unwrap();
        assert_eq!(
            count_layer_users("pack", Some(3), &mut tx).await.unwrap(),
            1
        );
        assert_eq!(
            count_layer_users("pack", Some(2), &mut tx).await.unwrap(),
            0
        );
        assert_eq!(count_layer_users("pack", None, &mut tx).await.unwrap(), 2);
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn deleting_the_newest_revision_never_reuses_its_number() {
        let pool = memory_pool().await;
        insert_instances(&pool, &[SOURCE]).await;
        publish(&pool, 1, "sha-1").await;
        publish(&pool, 2, "sha-2").await;

        let mut tx = pool.begin().await.unwrap();
        assert!(delete_revision("pack", 2, &mut tx).await.unwrap());
        assert!(!delete_revision("pack", 2, &mut tx).await.unwrap());
        assert_eq!(highest_revision("pack", &mut tx).await.unwrap(), Some(1));
        set_latest_revision("pack", 1, &mut tx).await.unwrap();
        tx.commit().await.unwrap();

        let pack = get_local_modpack("pack", &pool).await.unwrap().unwrap();
        assert_eq!(pack.latest_revision, 1);
        assert_eq!(pack.next_revision, 3);
        let listed = list_local_modpacks(&pool).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].latest_revision, 1);

        let mut tx = pool.begin().await.unwrap();
        assert!(
            !advance_local_modpack("pack", "Pack", 2, 2, SELECTION, &mut tx)
                .await
                .unwrap(),
            "a deleted revision number is not published again"
        );
        assert!(
            advance_local_modpack("pack", "Pack", 3, 3, SELECTION, &mut tx)
                .await
                .unwrap()
        );
        tx.commit().await.unwrap();
        let pack = get_local_modpack("pack", &pool).await.unwrap().unwrap();
        assert_eq!((pack.latest_revision, pack.next_revision), (3, 4));
    }

    #[tokio::test]
    async fn the_last_revision_leaves_nothing_to_point_at() {
        let pool = memory_pool().await;
        insert_instances(&pool, &[SOURCE]).await;
        publish(&pool, 1, "sha-1").await;

        let mut tx = pool.begin().await.unwrap();
        assert!(delete_revision("pack", 1, &mut tx).await.unwrap());
        assert_eq!(highest_revision("pack", &mut tx).await.unwrap(), None);
        assert!(delete_local_modpack("pack", &mut tx).await.unwrap());
        assert!(!delete_local_modpack("pack", &mut tx).await.unwrap());
        tx.commit().await.unwrap();

        assert!(get_local_modpack("pack", &pool).await.unwrap().is_none());
        assert!(list_local_modpacks(&pool).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn deleting_a_pack_deletes_its_revisions() {
        let pool = memory_pool().await;
        insert_instances(&pool, &[SOURCE]).await;
        publish(&pool, 1, "sha-1").await;
        publish(&pool, 2, "sha-2").await;

        let mut tx = pool.begin().await.unwrap();
        assert!(delete_local_modpack("pack", &mut tx).await.unwrap());
        tx.commit().await.unwrap();

        assert!(list_revisions("pack", &pool).await.unwrap().is_empty());
        assert!(get_revision("pack", 1, &pool).await.unwrap().is_none());
        let blobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM store_blobs")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(blobs, 2, "archives are left to the store's cleanup");
    }

    #[tokio::test]
    async fn followers_are_recomputed_against_the_remaining_latest() {
        let pool = memory_pool().await;
        insert_instances(
            &pool,
            &[SOURCE, "local:a", "local:b", "local:c", "local:d"],
        )
        .await;
        publish(&pool, 1, "sha-1").await;
        publish(&pool, 2, "sha-2").await;
        publish(&pool, 3, "sha-3").await;
        insert_local_layer(
            &pool,
            "modpack-layer:on-2",
            "local:a",
            Some(2),
            true,
        )
        .await;
        insert_local_layer(
            &pool,
            "modpack-layer:on-1",
            "local:b",
            Some(1),
            true,
        )
        .await;
        insert_local_layer(
            &pool,
            "modpack-layer:attention",
            "local:c",
            Some(2),
            true,
        )
        .await;
        insert_local_layer(
            &pool,
            "modpack-layer:unfollowed",
            "local:d",
            Some(2),
            false,
        )
        .await;
        sqlx::query(
            "UPDATE instance_modpack_layers SET sync_status = 'update_available', latest_available = '3' WHERE follow_updates = 1",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE instance_modpack_layers SET sync_status = 'needs_attention' WHERE id = 'modpack-layer:attention'",
        )
        .execute(&pool)
        .await
        .unwrap();

        let mut tx = pool.begin().await.unwrap();
        assert!(delete_revision("pack", 3, &mut tx).await.unwrap());
        let changed = refresh_followers("pack", 2, &mut tx).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(changed, ["local:a", "local:b"]);

        let rows = layer_states(&pool).await;
        let rows = rows
            .iter()
            .map(|(id, status, latest)| {
                (id.as_str(), status.as_str(), latest.as_deref())
            })
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                ("modpack-layer:attention", "needs_attention", Some("3")),
                ("modpack-layer:on-1", "update_available", Some("2")),
                ("modpack-layer:on-2", "up_to_date", None),
                ("modpack-layer:unfollowed", "up_to_date", None),
            ]
        );
    }

    #[tokio::test]
    async fn the_last_export_selection_is_kept_per_pack() {
        let pool = memory_pool().await;
        insert_instances(&pool, &[SOURCE]).await;
        assert_eq!(get_last_selection("pack", &pool).await.unwrap(), None);
        publish(&pool, 1, "sha-1").await;
        assert_eq!(
            get_last_selection("pack", &pool).await.unwrap(),
            Some(Some(SELECTION.to_string()))
        );

        let mut tx = pool.begin().await.unwrap();
        let narrower = r#"{"included":["mods/a.jar"],"excluded":["config"]}"#;
        assert!(
            advance_local_modpack("pack", "Pack", 2, 2, narrower, &mut tx)
                .await
                .unwrap()
        );
        tx.commit().await.unwrap();
        assert_eq!(
            get_last_selection("pack", &pool).await.unwrap(),
            Some(Some(narrower.to_string()))
        );

        sqlx::query(
            "INSERT INTO local_modpacks (id, name, latest_revision, created, modified) VALUES ('older', 'Older', 1, 0, 0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            get_last_selection("older", &pool).await.unwrap(),
            Some(None)
        );
    }
}
