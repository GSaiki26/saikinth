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
		SELECT id, name, source_instance_id, latest_revision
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
/// `source_instance_id`.
pub(crate) async fn insert_local_modpack(
    id: &str,
    name: &str,
    source_instance_id: &str,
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
			created,
			modified
		)
		VALUES (?, ?, ?, 1, ?, ?)
		",
        id,
        name,
        source_instance_id,
        now,
        now,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Moves a local modpack to `revision`, unless another revision was
/// published since `previous` was read. Returns whether it moved.
pub(crate) async fn advance_local_modpack(
    id: &str,
    name: &str,
    previous: i64,
    revision: i64,
    tx: &mut Transaction<'_, Sqlite>,
) -> crate::Result<bool> {
    let now = Utc::now().timestamp();
    let updated = sqlx::query!(
        "
		UPDATE local_modpacks
		SET name = ?, latest_revision = ?, modified = ?
		WHERE id = ? AND latest_revision = ?
		",
        name,
        revision,
        now,
        id,
        previous,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::instance::modpack_layers::test_support::{
        insert_instance, memory_pool,
    };
    use crate::state::{InstanceKind, InstanceLink};

    const SOURCE: &str = "local:source";

    async fn publish(pool: &SqlitePool, revision: i64, sha512: &str) {
        sqlx::query("INSERT INTO store_blobs (sha512, size, modified_as) VALUES (?, 1, 0)")
            .bind(sha512)
            .execute(pool)
            .await
            .unwrap();
        let mut tx = pool.begin().await.unwrap();
        if revision == 1 {
            insert_local_modpack("pack", "Pack", SOURCE, &mut tx)
                .await
                .unwrap();
        } else {
            assert!(
                advance_local_modpack(
                    "pack",
                    "Pack v2",
                    revision - 1,
                    revision,
                    &mut tx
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
            !advance_local_modpack("pack", "Stale", 1, 2, &mut tx)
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
}
