//! Decides which modpack layer, if any, an installed file belongs to.

use super::storage::{DeclaredFile, ModpackLayer};
use crate::state::{ContentProvenance, ContentSourceKind};
use std::collections::{HashMap, HashSet};

/// How a layer without complete declarations recognises its files, matching
/// the single-pack behaviour from before layers existed.
#[derive(Debug)]
pub(crate) enum LegacyRule {
    /// File hashes and project ids of the pack version.
    Identifiers {
        hashes: HashSet<String>,
        project_ids: HashSet<String>,
    },
    /// Content entries recorded with the pack's source kind.
    SourceKind {
        source_kind: ContentSourceKind,
        include_untracked: bool,
    },
}

/// What is known about an installed file.
pub(crate) struct FileFacts<'a> {
    pub relative_path: &'a str,
    pub sha1: &'a str,
    /// `None` when no content entry tracks the file.
    pub source_kind: Option<ContentSourceKind>,
    pub project_id: Option<&'a str>,
    pub version_id: Option<&'a str>,
}

/// The layer a file belongs to and how it relates to it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LayerMatch<'a> {
    pub layer_id: &'a str,
    pub provenance: ContentProvenance,
}

impl<'a> LayerMatch<'a> {
    fn of(layer: &'a LayerRules, provenance: ContentProvenance) -> Self {
        Self {
            layer_id: layer.layer_id.as_str(),
            provenance,
        }
    }
}

#[derive(Debug)]
struct LayerRules {
    layer_id: String,
    sha1_by_path: HashMap<String, String>,
    hashes: HashSet<String>,
    project_ids: HashSet<String>,
    source_kind: Option<(ContentSourceKind, bool)>,
}

impl LayerRules {
    fn matches_exactly(&self, facts: &FileFacts<'_>, path: &str) -> bool {
        self.sha1_by_path
            .get(path)
            .is_some_and(|sha1| sha1.eq_ignore_ascii_case(facts.sha1))
            || self.hashes.contains(facts.sha1)
            || self.source_kind.is_some_and(|(kind, include_untracked)| {
                facts.source_kind.map_or(include_untracked, |source_kind| {
                    source_kind == kind
                })
            })
    }

    fn declares_project(&self, project_id: &str) -> bool {
        self.project_ids.contains(project_id)
    }
}

/// Declarations of every layer of one instance, lowest position first.
#[derive(Debug)]
pub(crate) struct LayerMembership {
    layers: Vec<LayerRules>,
    resolutions: HashMap<String, String>,
}

impl LayerMembership {
    /// Builds the rules from the layers, the files each declares and the
    /// resolved version per project id.
    pub(crate) fn new(
        layers: &[ModpackLayer],
        declared: Vec<(String, DeclaredFile)>,
        resolutions: HashMap<String, String>,
    ) -> Self {
        let mut rules = layers
            .iter()
            .map(|layer| LayerRules {
                layer_id: layer.id.clone(),
                sha1_by_path: HashMap::new(),
                hashes: HashSet::new(),
                project_ids: HashSet::new(),
                source_kind: None,
            })
            .collect::<Vec<_>>();
        for (layer_id, file) in declared {
            let Some(layer) =
                rules.iter_mut().find(|rules| rules.layer_id == layer_id)
            else {
                continue;
            };
            let sha1 = file.sha1.to_ascii_lowercase();
            layer.hashes.insert(sha1.clone());
            layer.sha1_by_path.insert(file.relative_path, sha1);
            if let Some(project_id) = file.project_id {
                layer.project_ids.insert(project_id);
            }
        }

        Self {
            layers: rules,
            resolutions,
        }
    }

    /// Adds the pre-layer recognition rule to a layer with incomplete
    /// declarations.
    pub(crate) fn add_legacy_rule(&mut self, layer_id: &str, rule: LegacyRule) {
        let Some(layer) = self
            .layers
            .iter_mut()
            .find(|layer| layer.layer_id == layer_id)
        else {
            return;
        };
        match rule {
            LegacyRule::Identifiers {
                hashes,
                project_ids,
            } => {
                layer.hashes.extend(
                    hashes.into_iter().map(|hash| hash.to_ascii_lowercase()),
                );
                layer.project_ids.extend(project_ids);
            }
            LegacyRule::SourceKind {
                source_kind,
                include_untracked,
            } => layer.source_kind = Some((source_kind, include_untracked)),
        }
    }

    /// Whether `layer_id` is one of the instance's layers.
    pub(crate) fn contains_layer(&self, layer_id: &str) -> bool {
        self.layers.iter().any(|layer| layer.layer_id == layer_id)
    }

    /// Whether a file can only be matched once its project is known.
    pub(crate) fn matches_projects(&self) -> bool {
        self.layers
            .iter()
            .any(|layer| !layer.project_ids.is_empty())
    }

    /// The lowest layer whose declaration the file matches exactly wins;
    /// then a resolved project version; then the lowest layer declaring the
    /// file's path or project, as an override.
    pub(crate) fn classify(
        &self,
        facts: &FileFacts<'_>,
    ) -> Option<LayerMatch<'_>> {
        let path = facts.relative_path.trim_end_matches(".disabled");
        if let Some(layer) = self
            .layers
            .iter()
            .find(|layer| layer.matches_exactly(facts, path))
        {
            return Some(LayerMatch::of(layer, ContentProvenance::Pack));
        }

        if let (Some(project_id), Some(version_id)) =
            (facts.project_id, facts.version_id)
            && self
                .resolutions
                .get(project_id)
                .is_some_and(|resolved| resolved == version_id)
            && let Some(layer) = self
                .layers
                .iter()
                .find(|layer| layer.declares_project(project_id))
        {
            return Some(LayerMatch::of(layer, ContentProvenance::Resolved));
        }

        self.layers
            .iter()
            .find(|layer| layer.sha1_by_path.contains_key(path))
            .or_else(|| {
                let project_id = facts.project_id?;
                self.layers
                    .iter()
                    .find(|layer| layer.declares_project(project_id))
            })
            .map(|layer| LayerMatch::of(layer, ContentProvenance::Override))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::instance::modpack_layers::storage::LayerSourceType;
    use crate::api::instance::modpack_layers::test_support::{
        content, layer, override_file,
    };

    fn facts<'a>(
        relative_path: &'a str,
        sha1: &'a str,
        project_id: Option<&'a str>,
        version_id: Option<&'a str>,
    ) -> FileFacts<'a> {
        FileFacts {
            relative_path,
            sha1,
            source_kind: None,
            project_id,
            version_id,
        }
    }

    fn membership() -> LayerMembership {
        let layers = [
            layer("l0", 0, LayerSourceType::Modrinth),
            layer("l1", 1, LayerSourceType::Local),
            layer("l2", 2, LayerSourceType::File),
        ];
        let declared = vec![
            ("l1".to_string(), content("mods/a.jar", "AAA", "A", "va")),
            ("l0".to_string(), content("mods/a.jar", "aaa", "A", "va")),
            ("l0".to_string(), override_file("config/x.toml", "xxx")),
            ("l1".to_string(), content("mods/b.jar", "b1", "B", "vb1")),
            (
                "unknown".to_string(),
                content("mods/z.jar", "zzz", "Z", "vz"),
            ),
        ];
        let resolutions = HashMap::from([("B".to_string(), "vb2".to_string())]);
        LayerMembership::new(&layers, declared, resolutions)
    }

    fn classified(
        membership: &LayerMembership,
        facts: &FileFacts<'_>,
    ) -> Option<(String, ContentProvenance)> {
        membership
            .classify(facts)
            .map(|found| (found.layer_id.to_string(), found.provenance))
    }

    #[test]
    fn the_lowest_exact_declaration_wins() {
        let membership = membership();
        for path in ["mods/a.jar", "mods/a.jar.disabled", "mods/renamed.jar"] {
            let found =
                classified(&membership, &facts(path, "aaa", None, None));
            assert!(
                matches!(&found, Some((id, ContentProvenance::Pack)) if id == "l0"),
                "{path}: {found:?}"
            );
        }
    }

    #[test]
    fn a_resolved_version_belongs_to_the_declaring_layer() {
        let membership = membership();
        let found = classified(
            &membership,
            &facts("mods/b-2.jar", "b2", Some("B"), Some("vb2")),
        );
        assert!(
            matches!(&found, Some((id, ContentProvenance::Resolved)) if id == "l1"),
            "{found:?}"
        );
    }

    #[test]
    fn edited_declared_files_are_overrides() {
        let membership = membership();
        let edited = classified(
            &membership,
            &facts("config/x.toml", "edited", None, None),
        );
        assert!(
            matches!(&edited, Some((id, ContentProvenance::Override)) if id == "l0"),
            "{edited:?}"
        );
        let other_version = classified(
            &membership,
            &facts("mods/b-3.jar", "b3", Some("B"), Some("vb3")),
        );
        assert!(
            matches!(&other_version, Some((id, ContentProvenance::Override)) if id == "l1"),
            "{other_version:?}"
        );
    }

    #[test]
    fn unrelated_files_belong_to_no_layer() {
        let membership = membership();
        assert!(
            classified(
                &membership,
                &facts("mods/c.jar", "ccc", Some("C"), Some("vc"))
            )
            .is_none()
        );
        assert!(
            classified(&membership, &facts("mods/z.jar", "zzz", None, None))
                .is_none()
        );
        assert!(membership.contains_layer("l2"));
        assert!(!membership.contains_layer("unknown"));
        assert!(membership.matches_projects());
    }

    #[test]
    fn legacy_identifier_rules_match_hashes_and_projects() {
        let mut membership = LayerMembership::new(
            &[layer("legacy", 0, LayerSourceType::Modrinth)],
            Vec::new(),
            HashMap::new(),
        );
        assert!(!membership.matches_projects());
        membership.add_legacy_rule(
            "legacy",
            LegacyRule::Identifiers {
                hashes: HashSet::from(["CCC".to_string()]),
                project_ids: HashSet::from(["C".to_string()]),
            },
        );
        membership.add_legacy_rule(
            "missing",
            LegacyRule::Identifiers {
                hashes: HashSet::from(["ddd".to_string()]),
                project_ids: HashSet::new(),
            },
        );
        assert!(membership.matches_projects());
        assert!(matches!(
            classified(&membership, &facts("mods/c.jar", "ccc", None, None)),
            Some((_, ContentProvenance::Pack))
        ));
        assert!(matches!(
            classified(
                &membership,
                &facts("mods/c2.jar", "other", Some("C"), Some("vc2"))
            ),
            Some((_, ContentProvenance::Override))
        ));
        assert!(
            classified(&membership, &facts("mods/d.jar", "ddd", None, None))
                .is_none()
        );
    }

    #[test]
    fn legacy_source_kind_rules_follow_the_content_entry() {
        let rule = |include_untracked| {
            let mut membership = LayerMembership::new(
                &[layer("legacy", 0, LayerSourceType::Modrinth)],
                Vec::new(),
                HashMap::new(),
            );
            membership.add_legacy_rule(
                "legacy",
                LegacyRule::SourceKind {
                    source_kind: ContentSourceKind::ModrinthModpack,
                    include_untracked,
                },
            );
            membership
        };
        let with_kind = |source_kind| FileFacts {
            source_kind,
            ..facts("mods/a.jar", "aaa", None, None)
        };
        let lenient = rule(true);
        let strict = rule(false);
        assert!(
            lenient
                .classify(&with_kind(Some(ContentSourceKind::ModrinthModpack)))
                .is_some()
        );
        assert!(lenient.classify(&with_kind(None)).is_some());
        assert!(
            lenient
                .classify(&with_kind(Some(ContentSourceKind::Local)))
                .is_none()
        );
        assert!(strict.classify(&with_kind(None)).is_none());
        assert!(
            strict
                .classify(&with_kind(Some(ContentSourceKind::ModrinthModpack)))
                .is_some()
        );
    }
}
