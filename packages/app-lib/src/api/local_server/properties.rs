//! Reading and editing `server.properties` while keeping comments, unknown
//! keys and their order
use crate::ErrorKind;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Component, Path};

/// File the properties are read from, directly inside the server folder.
pub(super) const FILE_NAME: &str = "server.properties";

const DEFAULTS: [(&str, &str); 9] = [
    ("server-port", "25565"),
    ("server-ip", ""),
    ("motd", "A Minecraft Server"),
    ("max-players", "20"),
    ("difficulty", "easy"),
    ("gamemode", "survival"),
    ("online-mode", "true"),
    ("white-list", "false"),
    ("pvp", "true"),
];

const PORT_KEYS: [&str; 3] = ["server-port", "query.port", "rcon.port"];

const BOOLEAN_KEYS: [&str; 27] = [
    "accepts-transfers",
    "allow-flight",
    "allow-nether",
    "broadcast-console-to-ops",
    "broadcast-rcon-to-ops",
    "enable-command-block",
    "enable-jmx-monitoring",
    "enable-query",
    "enable-rcon",
    "enable-status",
    "enforce-secure-profile",
    "enforce-whitelist",
    "force-gamemode",
    "generate-structures",
    "hardcore",
    "hide-online-players",
    "log-ips",
    "online-mode",
    "prevent-proxy-connections",
    "pvp",
    "require-resource-pack",
    "spawn-animals",
    "spawn-monsters",
    "spawn-npcs",
    "sync-chunk-writes",
    "use-native-transport",
    "white-list",
];

const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];
const GAMEMODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];

#[derive(Serialize, Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct ServerProperty {
    pub key: String,
    pub value: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ServerProperties {
    /// Whether `server.properties` exists. When it does not, `properties`
    /// holds Minecraft's defaults for the common keys.
    pub exists: bool,
    pub properties: Vec<ServerProperty>,
}

#[derive(Serialize, Clone, Debug)]
pub struct ServerPropertiesWrite {
    pub properties: Vec<ServerProperty>,
    /// The server is running and only picks up the change after a restart.
    pub restart_required: bool,
}

enum Line {
    /// Comments and blank lines, kept verbatim.
    Verbatim(String),
    Entry {
        key: String,
        value: String,
        raw: String,
    },
}

/// Key of the whitelist switch, the one property a running server can
/// change from its console (`whitelist on|off`).
pub(super) const WHITELIST_KEY: &str = "white-list";

/// Whether the whitelist is on, as read by [`read`]; off when the key is
/// missing, like the server's default.
pub(super) fn whitelist_enabled(properties: &[ServerProperty]) -> bool {
    properties
        .iter()
        .find(|property| property.key == WHITELIST_KEY)
        .is_some_and(|property| property.value.trim() == "true")
}

/// The properties other than the whitelist switch.
pub(super) fn without_whitelist(
    properties: &[ServerProperty],
) -> impl Iterator<Item = &ServerProperty> {
    properties
        .iter()
        .filter(|property| property.key != WHITELIST_KEY)
}

/// Minecraft's defaults for the keys shown before the server first ran.
pub(super) fn defaults() -> Vec<ServerProperty> {
    DEFAULTS
        .iter()
        .map(|(key, value)| ServerProperty {
            key: (*key).to_string(),
            value: (*value).to_string(),
        })
        .collect()
}

fn parse(contents: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut physical = contents.lines();
    while let Some(first) = physical.next() {
        let trimmed = first.trim_start();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with('!')
        {
            lines.push(Line::Verbatim(first.to_string()));
            continue;
        }

        let mut raw = first.to_string();
        let mut logical = trimmed.to_string();
        while ends_with_continuation(&logical) {
            logical.pop();
            let Some(next) = physical.next() else {
                break;
            };
            raw.push('\n');
            raw.push_str(next);
            logical.push_str(next.trim_start());
        }

        let (key, value) = split_entry(&logical);
        lines.push(Line::Entry {
            key: unescape(key),
            value: unescape(value),
            raw,
        });
    }
    lines
}

fn ends_with_continuation(line: &str) -> bool {
    line.bytes().rev().take_while(|byte| *byte == b'\\').count() % 2 == 1
}

fn split_entry(line: &str) -> (&str, &str) {
    let mut escaped = false;
    let mut key_end = line.len();
    for (index, char) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match char {
            '\\' => escaped = true,
            '=' | ':' | ' ' | '\t' | '\x0c' => {
                key_end = index;
                break;
            }
            _ => {}
        }
    }
    let key = &line[..key_end];
    let rest = line[key_end..].trim_start_matches([' ', '\t', '\x0c']);
    let rest = rest
        .strip_prefix(['=', ':'])
        .map_or(rest, |rest| rest.trim_start_matches([' ', '\t', '\x0c']));
    (key, rest)
}

fn unescape(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(char) = chars.next() {
        if char != '\\' {
            result.push(char);
            continue;
        }
        match chars.next() {
            Some('t') => result.push('\t'),
            Some('n') => result.push('\n'),
            Some('r') => result.push('\r'),
            Some('f') => result.push('\x0c'),
            Some('u') => {
                let hex = chars.by_ref().take(4).collect::<String>();
                match u32::from_str_radix(&hex, 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    Some(decoded) => result.push(decoded),
                    None => {
                        result.push_str("\\u");
                        result.push_str(&hex);
                    }
                }
            }
            Some(other) => result.push(other),
            None => {}
        }
    }
    result
}

fn escape(value: &str, is_key: bool) -> String {
    let mut result = String::with_capacity(value.len());
    for (index, char) in value.chars().enumerate() {
        match char {
            '\\' => result.push_str("\\\\"),
            '\t' => result.push_str("\\t"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\x0c' => result.push_str("\\f"),
            '=' | ':' | '#' | '!' => {
                result.push('\\');
                result.push(char);
            }
            ' ' if is_key || index == 0 => result.push_str("\\ "),
            other => result.push(other),
        }
    }
    result
}

fn format_entry(property: &ServerProperty) -> String {
    format!(
        "{}={}",
        escape(&property.key, true),
        escape(&property.value, false)
    )
}

/// Properties in file order. A repeated key only counts at its last
/// occurrence, which is the one Java's `Properties` keeps.
pub(super) fn read(contents: &str) -> Vec<ServerProperty> {
    let entries = parse(contents)
        .into_iter()
        .filter_map(|line| match line {
            Line::Entry { key, value, .. } => {
                Some(ServerProperty { key, value })
            }
            Line::Verbatim(_) => None,
        })
        .collect::<Vec<_>>();
    let last_occurrence = entries
        .iter()
        .enumerate()
        .map(|(index, property)| (property.key.as_str(), index))
        .collect::<HashMap<_, _>>();
    let effective = entries
        .iter()
        .enumerate()
        .map(|(index, property)| {
            last_occurrence.get(property.key.as_str()) == Some(&index)
        })
        .collect::<Vec<_>>();
    entries
        .into_iter()
        .zip(effective)
        .filter_map(|(property, effective)| effective.then_some(property))
        .collect()
}

/// Rewrites `existing` so it holds exactly `properties`: changed values are
/// replaced in place, keys missing from `properties` are removed, and new
/// keys are appended in the given order. Comments are kept, so rendering
/// unchanged properties gives back `existing`. Of a repeated key only the
/// last occurrence, the one that takes effect, is rewritten; earlier ones
/// are kept as they are.
pub(super) fn render(
    existing: Option<&str>,
    properties: &[ServerProperty],
) -> String {
    let wanted = properties
        .iter()
        .map(|property| (property.key.as_str(), property))
        .collect::<HashMap<_, _>>();
    let mut written = HashSet::new();
    let mut output = Vec::new();

    match existing {
        Some(existing) => {
            let lines = parse(existing);
            let last_occurrence = lines
                .iter()
                .enumerate()
                .filter_map(|(index, line)| match line {
                    Line::Entry { key, .. } => Some((key.clone(), index)),
                    Line::Verbatim(_) => None,
                })
                .collect::<HashMap<_, _>>();
            for (index, line) in lines.into_iter().enumerate() {
                match line {
                    Line::Verbatim(raw) => output.push(raw),
                    Line::Entry { key, value, raw } => {
                        let Some(property) = wanted.get(key.as_str()) else {
                            continue;
                        };
                        if last_occurrence.get(&key) != Some(&index)
                            || property.value == value
                        {
                            output.push(raw);
                        } else {
                            output.push(format_entry(property));
                        }
                        written.insert(key);
                    }
                }
            }
        }
        None => output.push("#Minecraft server properties".to_string()),
    }

    output.extend(
        properties
            .iter()
            .filter(|property| !written.contains(&property.key))
            .map(format_entry),
    );

    let mut rendered = output.join("\n");
    rendered.push('\n');
    rendered
}

fn invalid(key: &str, reason: impl Into<String>) -> crate::Error {
    ErrorKind::InvalidServerProperty {
        key: key.to_string(),
        reason: reason.into(),
    }
    .into()
}

/// Checks keys are unique and single-line and that known keys hold values
/// Minecraft accepts: ports, booleans, difficulty and game mode names or
/// legacy ids, numeric ranges, IP addresses and a `level-name` inside the
/// server folder.
pub(super) fn validate(properties: &[ServerProperty]) -> crate::Result<()> {
    let mut keys = HashSet::new();
    for ServerProperty { key, value } in properties {
        if key.is_empty() || key.chars().any(char::is_control) {
            return Err(invalid(key, "keys must be non-empty and on one line"));
        }
        if !keys.insert(key.as_str()) {
            return Err(invalid(key, "the key appears more than once"));
        }
        validate_value(key, value)?;
    }
    Ok(())
}

fn validate_value(key: &str, value: &str) -> crate::Result<()> {
    if PORT_KEYS.contains(&key) {
        return match value.parse::<u16>() {
            Ok(port) if port > 0 => Ok(()),
            _ => Err(invalid(key, "must be a port between 1 and 65535")),
        };
    }
    if BOOLEAN_KEYS.contains(&key) {
        return match value {
            "true" | "false" => Ok(()),
            _ => Err(invalid(key, "must be true or false")),
        };
    }

    match key {
        "difficulty" => validate_choice(key, value, &DIFFICULTIES),
        "gamemode" => validate_choice(key, value, &GAMEMODES),
        "max-players" | "spawn-protection" => {
            validate_range(key, value, 0, i64::from(i32::MAX))
        }
        "view-distance" | "simulation-distance" => {
            validate_range(key, value, 2, 32)
        }
        "max-world-size" => validate_range(key, value, 1, 29_999_984),
        "server-ip" => {
            if value.is_empty() || value.parse::<IpAddr>().is_ok() {
                Ok(())
            } else {
                Err(invalid(key, "must be empty or an IP address"))
            }
        }
        "level-name" => {
            let path = Path::new(value);
            if !value.is_empty()
                && path
                    .components()
                    .all(|component| matches!(component, Component::Normal(_)))
            {
                Ok(())
            } else {
                Err(invalid(
                    key,
                    "must be a folder name inside the server directory",
                ))
            }
        }
        _ => {
            if value.contains(['\n', '\r']) {
                Err(invalid(key, "values must be on one line"))
            } else {
                Ok(())
            }
        }
    }
}

/// Accepts the names Minecraft writes and the legacy numeric ids.
fn validate_choice(
    key: &str,
    value: &str,
    choices: &[&str],
) -> crate::Result<()> {
    let numeric = value
        .parse::<usize>()
        .is_ok_and(|index| index < choices.len());
    if numeric || choices.contains(&value) {
        Ok(())
    } else {
        Err(invalid(
            key,
            format!("must be one of {}", choices.join(", ")),
        ))
    }
}

fn validate_range(
    key: &str,
    value: &str,
    min: i64,
    max: i64,
) -> crate::Result<()> {
    match value.parse::<i64>() {
        Ok(number) if (min..=max).contains(&number) => Ok(()),
        _ => Err(invalid(
            key,
            format!("must be a number from {min} to {max}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn property(key: &str, value: &str) -> ServerProperty {
        ServerProperty {
            key: key.to_string(),
            value: value.to_string(),
        }
    }

    fn validation_reason(key: &str, value: &str) -> Option<String> {
        validate(&[property(key, value)]).err().map(|error| {
            match error.downcast_ref::<ErrorKind>() {
                Some(ErrorKind::InvalidServerProperty {
                    key: rejected,
                    reason,
                }) => {
                    assert_eq!(rejected, key);
                    reason.clone()
                }
                other => panic!("unexpected error {other:?}"),
            }
        })
    }

    #[test]
    fn reads_entries_in_order_skipping_comments() {
        let contents = "#Minecraft server properties\n\
            #Mon Dec 15 2026\n\
            \n\
            motd=Hello world\n\
            server-port = 25566\n\
            ! bang comment\n\
            custom.plugin:value\n\
            spaced value with spaces\n";
        assert_eq!(
            read(contents),
            vec![
                property("motd", "Hello world"),
                property("server-port", "25566"),
                property("custom.plugin", "value"),
                property("spaced", "value with spaces"),
            ]
        );
    }

    #[test]
    fn reads_escapes_and_continuations() {
        let contents = "motd=\\u00A7aGreen \\= text\\\n    continued\n\
            key\\ with\\ space=1\n\
            trailing=ends with backslash\\\\\n";
        assert_eq!(
            read(contents),
            vec![
                property("motd", "\u{a7}aGreen = textcontinued"),
                property("key with space", "1"),
                property("trailing", "ends with backslash\\"),
            ]
        );
    }

    #[test]
    fn repeated_keys_count_at_their_last_occurrence() {
        let contents = "a=1\nb=2\na=3\n";
        assert_eq!(
            read(contents),
            vec![property("b", "2"), property("a", "3")]
        );
    }

    #[test]
    fn render_without_file_writes_header_and_entries() {
        let rendered =
            render(None, &[property("motd", "Hi"), property("pvp", "false")]);
        assert_eq!(
            rendered,
            "#Minecraft server properties\nmotd=Hi\npvp=false\n"
        );
    }

    #[test]
    fn render_keeps_comments_unknown_keys_and_unchanged_lines() {
        let existing = "#header\nmotd = Old\n# keep me\ncustom.key:  odd  spacing\npvp=true\n";
        let rendered = render(
            Some(existing),
            &[
                property("motd", "New"),
                property("custom.key", "odd  spacing"),
                property("pvp", "true"),
            ],
        );
        assert_eq!(
            rendered,
            "#header\nmotd=New\n# keep me\ncustom.key:  odd  spacing\npvp=true\n"
        );
    }

    #[test]
    fn render_removes_missing_keys_and_appends_new_ones_in_order() {
        let existing = "a=1\nb=2\n";
        let rendered = render(
            Some(existing),
            &[property("b", "2"), property("z", "26"), property("c", "3")],
        );
        assert_eq!(rendered, "b=2\nz=26\nc=3\n");
    }

    #[test]
    fn unchanged_save_of_duplicates_is_a_no_op() {
        let existing = "#header\na=1\nb=2\n# note\na=3\n";
        let rendered = render(Some(existing), &read(existing));
        assert_eq!(rendered, existing);
    }

    #[test]
    fn changing_a_duplicate_rewrites_its_effective_occurrence() {
        let existing = "a=1\nb=2\na=3\n";
        let changed =
            render(Some(existing), &[property("b", "2"), property("a", "4")]);
        assert_eq!(changed, "a=1\nb=2\na=4\n");
        assert_eq!(
            read(&changed),
            vec![property("b", "2"), property("a", "4")]
        );

        let removed = render(Some(existing), &[property("b", "2")]);
        assert_eq!(removed, "b=2\n");
    }

    #[test]
    fn unchanged_save_is_a_no_op() {
        let existing = "#Minecraft server properties\n#Mon Dec 15 2026\nmotd = Hi\\\n  there\nserver-port:25565\n\npvp true\n";
        assert_eq!(render(Some(existing), &read(existing)), existing);
    }

    #[test]
    fn rendered_values_read_back_unchanged() {
        let properties = vec![
            property("motd", " leading space, = and : and # and !"),
            property("key with space", "tab\there\\backslash"),
            property("multi", "line\nbreak"),
            property("unicode", "\u{a7}6gold"),
        ];
        assert_eq!(read(&render(None, &properties)), properties);
    }

    #[test]
    fn defaults_validate() {
        validate(&defaults()).unwrap();
    }

    #[test]
    fn validates_ports() {
        for key in PORT_KEYS {
            assert_eq!(validation_reason(key, "1"), None);
            assert_eq!(validation_reason(key, "65535"), None);
            for value in ["0", "65536", "-1", "port", ""] {
                assert!(
                    validation_reason(key, value).is_some(),
                    "{key}={value}"
                );
            }
        }
    }

    #[test]
    fn validates_booleans() {
        for key in BOOLEAN_KEYS {
            assert_eq!(validation_reason(key, "true"), None);
            assert_eq!(validation_reason(key, "false"), None);
            for value in ["TRUE", "yes", "1", ""] {
                assert!(
                    validation_reason(key, value).is_some(),
                    "{key}={value}"
                );
            }
        }
    }

    #[test]
    fn validates_difficulty_and_gamemode_names_and_legacy_ids() {
        for (key, choices) in
            [("difficulty", DIFFICULTIES), ("gamemode", GAMEMODES)]
        {
            for (index, name) in choices.iter().enumerate() {
                assert_eq!(validation_reason(key, name), None);
                assert_eq!(validation_reason(key, &index.to_string()), None);
            }
            for value in ["4", "-1", "Easy", "extreme", ""] {
                assert!(
                    validation_reason(key, value).is_some(),
                    "{key}={value}"
                );
            }
        }
    }

    #[test]
    fn validates_numeric_ranges() {
        let cases = [
            ("max-players", 0, i64::from(i32::MAX)),
            ("spawn-protection", 0, i64::from(i32::MAX)),
            ("view-distance", 2, 32),
            ("simulation-distance", 2, 32),
            ("max-world-size", 1, 29_999_984),
        ];
        for (key, min, max) in cases {
            assert_eq!(validation_reason(key, &min.to_string()), None);
            assert_eq!(validation_reason(key, &max.to_string()), None);
            for value in [(min - 1).to_string(), (max + 1).to_string()] {
                assert!(
                    validation_reason(key, &value).is_some(),
                    "{key}={value}"
                );
            }
            assert!(validation_reason(key, "ten").is_some());
        }
    }

    #[test]
    fn validates_server_ip() {
        for value in ["", "127.0.0.1", "::1", "0.0.0.0"] {
            assert_eq!(validation_reason("server-ip", value), None);
        }
        for value in ["localhost", "1.2.3", "example.com"] {
            assert!(validation_reason("server-ip", value).is_some());
        }
    }

    #[test]
    fn validates_level_name_stays_inside_server() {
        for value in ["world", "worlds/survival", "My World"] {
            assert_eq!(validation_reason("level-name", value), None);
        }
        for value in ["", "..", "../outside", "world/../../outside", "/abs"] {
            assert!(
                validation_reason("level-name", value).is_some(),
                "{value}"
            );
        }
    }

    #[test]
    fn rejects_bad_keys_duplicates_and_multiline_values() {
        assert!(validation_reason("", "x").is_some());
        assert!(validation_reason("bad\nkey", "x").is_some());
        assert!(validation_reason("motd", "two\nlines").is_some());
        assert_eq!(validation_reason("motd", "unicode \u{a7}c ok"), None);

        let error = validate(&[property("motd", "a"), property("motd", "b")])
            .unwrap_err();
        assert!(matches!(
            error.downcast_ref::<ErrorKind>(),
            Some(ErrorKind::InvalidServerProperty { key, .. }) if key == "motd"
        ));
    }
}
