//! Picks the version of a project that several layers declare in different
//! versions.

use crate::State;
use crate::state::{
    CachedEntry, ModLoader, ProjectType, ReleaseChannel, Version,
};

/// What a resolved version has to satisfy.
pub(super) struct ResolveInputs<'a> {
    pub project_id: &'a str,
    pub project_type: Option<ProjectType>,
    pub game_version: &'a str,
    pub loader: ModLoader,
    pub channel: ReleaseChannel,
    /// Exact versions other layer files depend on. Every candidate must be
    /// one of them when any is set.
    pub pinned: &'a [String],
}

/// The newest version of the project, by publication date, that runs on the
/// instance and its release channel allows. Release types are tried from
/// most to least stable. `None` when no version qualifies or the project is
/// unknown.
pub(super) async fn resolve(
    inputs: &ResolveInputs<'_>,
    state: &State,
) -> crate::Result<Option<Version>> {
    let Some(versions) = CachedEntry::get_project_versions(
        inputs.project_id,
        None,
        &state.pool,
        &state.api_semaphore,
    )
    .await?
    else {
        return Ok(None);
    };

    Ok(pick(versions, inputs))
}

fn pick(versions: Vec<Version>, inputs: &ResolveInputs<'_>) -> Option<Version> {
    let compatible = versions
        .into_iter()
        .filter(|version| {
            version
                .game_versions
                .iter()
                .any(|game_version| game_version == inputs.game_version)
                && loader_accepts(
                    inputs.project_type,
                    inputs.loader,
                    &version.loaders,
                )
                && (inputs.pinned.is_empty()
                    || inputs.pinned.iter().all(|pinned| *pinned == version.id))
        })
        .collect::<Vec<_>>();

    for version_types in inputs.channel.version_type_fallbacks() {
        let newest = compatible
            .iter()
            .filter(|version| {
                version_types.contains(&version.version_type.as_str())
            })
            .max_by_key(|version| version.date_published);
        if let Some(newest) = newest {
            return Some(newest.clone());
        }
    }

    None
}

/// Whether a version built for `loaders` runs on an instance with
/// `instance_loader`. Mods need the instance loader, where Quilt also runs
/// Fabric mods; other content needs a loader of its own content type.
pub(super) fn loader_accepts(
    project_type: Option<ProjectType>,
    instance_loader: ModLoader,
    loaders: &[String],
) -> bool {
    match project_type {
        Some(ProjectType::Mod) | None => loaders.iter().any(|loader| {
            loader == instance_loader.as_str()
                || (instance_loader == ModLoader::Quilt
                    && loader == ModLoader::Fabric.as_str())
        }),
        Some(
            project_type @ (ProjectType::DataPack
            | ProjectType::ResourcePack
            | ProjectType::ShaderPack),
        ) => loaders.iter().any(|loader| {
            project_type.get_loaders().contains(&loader.as_str())
        }),
    }
}

/// One comparable part of a loader version id.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum VersionPart<'a> {
    /// A pre-release tag (`beta`, `rc`, …). Sorts below numbers and below
    /// the end of the id, so `0.16.0-beta` is older than `0.16.0`.
    Tag(&'a str),
    Number(u64),
}

fn version_parts(value: &str) -> impl Iterator<Item = VersionPart<'_>> {
    let core = value.split_once('+').map_or(value, |(core, _)| core);
    let mut rest = core;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
        let first = rest.chars().next()?;
        let digits = first.is_ascii_digit();
        let end = rest
            .find(|c: char| {
                !c.is_ascii_alphanumeric() || c.is_ascii_digit() != digits
            })
            .unwrap_or(rest.len());
        let (part, tail) = rest.split_at(end);
        rest = tail;
        Some(if digits {
            VersionPart::Number(part.parse().unwrap_or(u64::MAX))
        } else {
            VersionPart::Tag(part)
        })
    })
}

/// Orders loader version ids by their numeric parts, so `0.16.10` is newer
/// than `0.16.9`. Alphabetic parts are pre-release tags: `0.16.0-beta.2` is
/// older than `0.16.0`. Build metadata after `+` is ignored.
pub(super) fn compare_loader_versions(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    let mut left = version_parts(a);
    let mut right = version_parts(b);
    loop {
        let ordering = match (left.next(), right.next()) {
            (None, None) => return a.cmp(b),
            (Some(VersionPart::Tag(_)), None) => Ordering::Less,
            (Some(VersionPart::Number(_)), None) => Ordering::Greater,
            (None, Some(VersionPart::Tag(_))) => Ordering::Greater,
            (None, Some(VersionPart::Number(_))) => Ordering::Less,
            (Some(VersionPart::Tag(x)), Some(VersionPart::Tag(y))) => x
                .bytes()
                .map(|b| b.to_ascii_lowercase())
                .cmp(y.bytes().map(|b| b.to_ascii_lowercase())),
            (Some(x), Some(y)) => x.cmp(&y),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    fn version(
        id: &str,
        game_versions: &[&str],
        loaders: &[&str],
        version_type: &str,
        day: u32,
    ) -> Version {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "project_id": "project",
            "author_id": "author",
            "featured": false,
            "name": id,
            "version_number": id,
            "changelog_url": null,
            "date_published": format!("2024-01-{day:02}T00:00:00Z"),
            "downloads": 0,
            "version_type": version_type,
            "files": [],
            "dependencies": [],
            "game_versions": game_versions,
            "loaders": loaders,
        }))
        .unwrap()
    }

    fn inputs<'a>(
        loader: ModLoader,
        channel: ReleaseChannel,
        pinned: &'a [String],
    ) -> ResolveInputs<'a> {
        ResolveInputs {
            project_id: "project",
            project_type: Some(ProjectType::Mod),
            game_version: "1.21.1",
            loader,
            channel,
            pinned,
        }
    }

    fn picked(
        versions: Vec<Version>,
        inputs: &ResolveInputs<'_>,
    ) -> Option<String> {
        pick(versions, inputs).map(|version| version.id)
    }

    #[test]
    fn only_versions_for_the_game_version_and_loader_qualify() {
        let versions = vec![
            version("old-game", &["1.20.1"], &["fabric"], "release", 9),
            version("forge", &["1.21.1"], &["forge"], "release", 8),
            version("match", &["1.20.1", "1.21.1"], &["fabric"], "release", 1),
        ];
        assert_eq!(
            picked(
                versions.clone(),
                &inputs(ModLoader::Fabric, ReleaseChannel::Release, &[])
            )
            .as_deref(),
            Some("match")
        );
        assert_eq!(
            picked(
                versions,
                &inputs(ModLoader::NeoForge, ReleaseChannel::Release, &[])
            ),
            None
        );
    }

    #[test]
    fn quilt_instances_take_fabric_versions_but_not_the_reverse() {
        let fabric =
            vec![version("fabric", &["1.21.1"], &["fabric"], "release", 1)];
        let quilt =
            vec![version("quilt", &["1.21.1"], &["quilt"], "release", 1)];
        assert_eq!(
            picked(
                fabric,
                &inputs(ModLoader::Quilt, ReleaseChannel::Release, &[])
            )
            .as_deref(),
            Some("fabric")
        );
        assert_eq!(
            picked(
                quilt,
                &inputs(ModLoader::Fabric, ReleaseChannel::Release, &[])
            ),
            None
        );
    }

    #[test]
    fn the_channel_widens_only_when_nothing_stabler_exists() {
        let mixed = vec![
            version("release", &["1.21.1"], &["fabric"], "release", 1),
            version("beta", &["1.21.1"], &["fabric"], "beta", 5),
            version("alpha", &["1.21.1"], &["fabric"], "alpha", 9),
        ];
        let pick_with = |versions: Vec<Version>, channel| {
            picked(versions, &inputs(ModLoader::Fabric, channel, &[]))
        };
        assert_eq!(
            pick_with(mixed.clone(), ReleaseChannel::Release).as_deref(),
            Some("release")
        );
        assert_eq!(
            pick_with(mixed.clone(), ReleaseChannel::Beta).as_deref(),
            Some("beta")
        );
        assert_eq!(
            pick_with(mixed, ReleaseChannel::Alpha).as_deref(),
            Some("alpha")
        );

        let unstable = vec![
            version("beta", &["1.21.1"], &["fabric"], "beta", 1),
            version("alpha", &["1.21.1"], &["fabric"], "alpha", 9),
        ];
        assert_eq!(
            pick_with(unstable, ReleaseChannel::Release).as_deref(),
            Some("beta")
        );
        let alpha_only =
            vec![version("alpha", &["1.21.1"], &["fabric"], "alpha", 1)];
        assert_eq!(
            pick_with(alpha_only, ReleaseChannel::Release).as_deref(),
            Some("alpha")
        );
    }

    #[test]
    fn the_newest_by_publication_date_wins() {
        let versions = vec![
            version("older", &["1.21.1"], &["fabric"], "release", 2),
            version("newest", &["1.21.1"], &["fabric"], "release", 20),
            version("middle", &["1.21.1"], &["fabric"], "release", 10),
        ];
        assert_eq!(
            picked(
                versions,
                &inputs(ModLoader::Fabric, ReleaseChannel::Release, &[])
            )
            .as_deref(),
            Some("newest")
        );
    }

    #[test]
    fn exact_pins_restrict_the_candidates() {
        let versions = vec![
            version("pinned", &["1.21.1"], &["fabric"], "release", 1),
            version("newer", &["1.21.1"], &["fabric"], "release", 9),
        ];
        let pinned = vec!["pinned".to_string()];
        assert_eq!(
            picked(
                versions.clone(),
                &inputs(ModLoader::Fabric, ReleaseChannel::Release, &pinned)
            )
            .as_deref(),
            Some("pinned")
        );
        let conflicting = vec!["pinned".to_string(), "newer".to_string()];
        assert_eq!(
            picked(
                versions.clone(),
                &inputs(
                    ModLoader::Fabric,
                    ReleaseChannel::Release,
                    &conflicting
                )
            ),
            None
        );
        let unknown = vec!["gone".to_string()];
        assert_eq!(
            picked(
                versions,
                &inputs(ModLoader::Fabric, ReleaseChannel::Release, &unknown)
            ),
            None
        );
    }

    #[test]
    fn no_version_means_no_candidate() {
        assert_eq!(
            picked(
                Vec::new(),
                &inputs(ModLoader::Fabric, ReleaseChannel::Alpha, &[])
            ),
            None
        );
    }

    #[test]
    fn non_mod_content_needs_a_loader_of_its_type() {
        let loaders = |values: &[&str]| {
            values.iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        assert!(loader_accepts(
            Some(ProjectType::ResourcePack),
            ModLoader::Fabric,
            &loaders(&["minecraft"])
        ));
        assert!(!loader_accepts(
            Some(ProjectType::ResourcePack),
            ModLoader::Fabric,
            &loaders(&["fabric"])
        ));
        assert!(loader_accepts(
            Some(ProjectType::ShaderPack),
            ModLoader::Vanilla,
            &loaders(&["iris"])
        ));
        assert!(loader_accepts(
            Some(ProjectType::DataPack),
            ModLoader::Forge,
            &loaders(&["datapack"])
        ));
        assert!(loader_accepts(None, ModLoader::Forge, &loaders(&["forge"])));
        assert!(!loader_accepts(
            Some(ProjectType::Mod),
            ModLoader::Forge,
            &loaders(&["neoforge"])
        ));
    }

    #[test]
    fn loader_versions_compare_numerically() {
        assert_eq!(
            compare_loader_versions("0.16.10", "0.16.9"),
            Ordering::Greater
        );
        assert_eq!(
            compare_loader_versions("0.16.9", "0.16.10"),
            Ordering::Less
        );
        assert_eq!(compare_loader_versions("1.0", "1.0"), Ordering::Equal);
        assert_eq!(compare_loader_versions("1.0.1", "1.0"), Ordering::Greater);
        assert_eq!(
            compare_loader_versions("21.1.77", "21.1.100"),
            Ordering::Less
        );
        assert_eq!(
            compare_loader_versions("1.20.1-47.2.0", "1.20.1-47.10.0"),
            Ordering::Less
        );
    }
}
