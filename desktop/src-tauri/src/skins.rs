//! Custom interface skins, stored beside `config.json`.
//!
//! A custom skin is data, never CSS: the frontend turns it into custom
//! properties, and this module is the trust boundary for anything that arrives
//! from a `.cowskin` file. The same validation rules exist in
//! `desktop/src/appearance.tsx` for immediate feedback; this copy is the one
//! that protects the app from a shared file.
//!
//! The file is separate from `config.json` because that file is re-read on every
//! device-local command, and a skin may carry a background image (ADR-0085).

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The skins this build ships. A custom skin may derive from one of these.
pub const BUILTIN_SKINS: &[&str] = &["cowbot", "mono", "terminal", "meadow", "ocean", "sepia"];

/// How many custom skins a device may keep.
pub const MAX_SKINS: usize = 20;

/// Largest `data:` image accepted, in characters (about 2 MB decoded).
const MAX_IMAGE_CHARS: usize = 2_800_000;

/// Largest `.cowskin` file read from disk.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Longest accepted skin name.
const MAX_NAME_CHARS: usize = 48;

/// Color tokens a skin may set. Derived tokens (`--rule`, `--brass-soft`, …)
/// follow these automatically, and `*-rgb` companions are computed by the
/// frontend, so a file never has to supply them.
pub const COLOR_TOKENS: &[&str] = &[
    "--ink",
    "--ink-panel",
    "--ink-raised",
    "--ink-hover",
    "--paper",
    "--paper-dim",
    "--paper-faint",
    "--brass",
    "--brass-ink",
    "--sage",
    "--danger",
    "--danger-strong",
    "--danger-contrast",
    "--warning",
    "--chrome-bg",
    "--chrome-bg-deep",
    "--icon-tile",
    "--chart-messages",
    "--chart-memory",
    "--chart-system",
    "--chart-tools",
    "--chart-buffer",
    "--role-user",
];

pub const FONTS: &[&str] = &["system-sans", "system-serif", "system-mono"];
pub const RADII: &[&str] = &["sharp", "soft", "round"];
pub const BACKGROUND_KINDS: &[&str] = &["none", "color", "texture", "image"];
pub const TEXTURES: &[&str] = &["none", "dots", "grid", "grain"];

/// One mode's color overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkinPalette {
    #[serde(default)]
    pub tokens: BTreeMap<String, String>,
}

/// The optional page background a skin paints behind the app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkinBackground {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// How far the background shows through the panes, 0 (opaque) to 1.
    #[serde(default)]
    pub overlay: f32,
}

impl Default for SkinBackground {
    fn default() -> Self {
        Self {
            kind: "none".to_string(),
            color: None,
            texture: None,
            image: None,
            overlay: 0.0,
        }
    }
}

/// A user-created or installed skin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomSkin {
    pub id: String,
    pub name: String,
    /// Built-in skin the palette derives from; missing tokens fall back to it.
    pub base: String,
    pub modes: SkinModes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mono: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<SkinBackground>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkinModes {
    #[serde(default)]
    pub light: SkinPalette,
    #[serde(default)]
    pub dark: SkinPalette,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct SkinStore {
    #[serde(default = "store_version")]
    version: u32,
    #[serde(default)]
    skins: Vec<CustomSkin>,
}

fn store_version() -> u32 {
    1
}

/// Path of the custom skin store inside the app data directory.
pub fn skins_path(data_dir: &Path) -> PathBuf {
    data_dir.join("skins.json")
}

/// Read every custom skin.
///
/// A missing file is an empty list. A corrupt one is reported on stderr and
/// treated as empty, the same way `config.json` failures never block startup.
pub fn load(path: &Path) -> Vec<CustomSkin> {
    match fs::read_to_string(path) {
        Ok(contents) => match serde_json::from_str::<SkinStore>(&contents) {
            Ok(store) => store.skins,
            Err(error) => {
                eprintln!(
                    "warning: failed to read {}: {error}; ignoring custom skins",
                    path.display()
                );
                Vec::new()
            }
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            eprintln!(
                "warning: failed to read {}: {error}; ignoring custom skins",
                path.display()
            );
            Vec::new()
        }
    }
}

/// Write the store atomically with owner-only permissions.
fn save(path: &Path, skins: &[CustomSkin]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let store = SkinStore {
        version: 1,
        skins: skins.to_vec(),
    };
    let contents = serde_json::to_string_pretty(&store)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let temporary = path.with_extension("json.tmp");
    write_private(&temporary, &contents)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temporary, path)
}

fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()
}

/// Add or replace a skin, keeping at most `MAX_SKINS` entries.
pub fn upsert(path: &Path, skin: CustomSkin) -> Result<(), String> {
    validate(&skin)?;
    let mut skins = load(path);
    match skins.iter_mut().find(|existing| existing.id == skin.id) {
        Some(existing) => *existing = skin,
        None => {
            if skins.len() >= MAX_SKINS {
                return Err(format!(
                    "A device can keep at most {MAX_SKINS} custom skins."
                ));
            }
            skins.push(skin);
        }
    }
    save(path, &skins).map_err(|error| format!("failed to write {}: {error}", path.display()))
}

/// Remove a skin. A missing id is not an error.
pub fn remove(path: &Path, id: &str) -> Result<(), String> {
    let mut skins = load(path);
    skins.retain(|skin| skin.id != id);
    save(path, &skins).map_err(|error| format!("failed to write {}: {error}", path.display()))
}

/// Whether `id` names a skin this device can show.
pub fn exists(path: &Path, id: &str) -> bool {
    BUILTIN_SKINS.contains(&id) || load(path).iter().any(|skin| skin.id == id)
}

/// Parse and validate a `.cowskin` document.
///
/// The wrapper carries its own `format` and `version` so a stray JSON file is
/// rejected with a message that says what it should be, not a serde error.
pub fn parse_document(text: &str) -> Result<CustomSkin, String> {
    #[derive(Deserialize)]
    struct Wrapper {
        format: String,
        version: u32,
        skin: CustomSkin,
    }

    let wrapper: Wrapper =
        serde_json::from_str(text).map_err(|_| "This file is not a CowBot skin.".to_string())?;
    if wrapper.format != "cowskin" {
        return Err("This file is not a CowBot skin.".to_string());
    }
    if wrapper.version != 1 {
        return Err("This skin was made by a newer CowBot.".to_string());
    }
    validate(&wrapper.skin)?;
    Ok(wrapper.skin)
}

/// Serialize a skin as a `.cowskin` document.
pub fn export_document(skin: &CustomSkin) -> Result<String, String> {
    serde_json::to_string_pretty(&serde_json::json!({
        "format": "cowskin",
        "version": 1,
        "skin": skin,
    }))
    .map_err(|error| format!("failed to serialize skin: {error}"))
}

/// Read a `.cowskin` file, with a size cap before parsing.
pub fn read_file(path: &Path) -> Result<CustomSkin, String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err("This skin file is too large.".to_string());
    }
    let text = fs::read_to_string(path)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    parse_document(&text)
}

/// Write a skin to `path` as a `.cowskin` document.
pub fn write_file(path: &Path, skin: &CustomSkin) -> Result<(), String> {
    let contents = export_document(skin)?;
    fs::write(path, contents)
        .map_err(|error| format!("failed to write {}: {error}", path.display()))
}

/// Check every field a shared file could carry.
pub fn validate(skin: &CustomSkin) -> Result<(), String> {
    validate_id(&skin.id)?;

    let name = skin.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err("A skin name must be 1 to 48 characters.".to_string());
    }
    if !BUILTIN_SKINS.contains(&skin.base.as_str()) {
        return Err("A skin must derive from a built-in skin.".to_string());
    }
    if let Some(font) = &skin.font {
        if !FONTS.contains(&font.as_str()) {
            return Err("Unknown skin font.".to_string());
        }
    }
    if let Some(mono) = &skin.mono {
        if !FONTS.contains(&mono.as_str()) {
            return Err("Unknown skin code font.".to_string());
        }
    }
    if let Some(radius) = &skin.radius {
        if !RADII.contains(&radius.as_str()) {
            return Err("Unknown skin corner style.".to_string());
        }
    }
    validate_palette(&skin.modes.light)?;
    validate_palette(&skin.modes.dark)?;
    if let Some(background) = &skin.background {
        validate_background(background)?;
    }
    Ok(())
}

fn validate_id(id: &str) -> Result<(), String> {
    if !id.starts_with("custom-") || id.len() < 8 || id.len() > 64 {
        return Err("Invalid skin id.".to_string());
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err("Invalid skin id.".to_string());
    }
    Ok(())
}

fn validate_palette(palette: &SkinPalette) -> Result<(), String> {
    for (token, value) in &palette.tokens {
        if !COLOR_TOKENS.contains(&token.as_str()) {
            return Err(format!("Unknown skin token: {token}"));
        }
        if !is_hex_color(value) {
            return Err(format!("{token} must be a #rrggbb color."));
        }
    }
    Ok(())
}

fn validate_background(background: &SkinBackground) -> Result<(), String> {
    if !BACKGROUND_KINDS.contains(&background.kind.as_str()) {
        return Err("Unknown background kind.".to_string());
    }
    if let Some(color) = &background.color {
        if !is_paint_color(color) {
            return Err("The background color must be #rrggbb.".to_string());
        }
    }
    if let Some(texture) = &background.texture {
        if !TEXTURES.contains(&texture.as_str()) {
            return Err("Unknown background texture.".to_string());
        }
    }
    if !(0.0..=1.0).contains(&background.overlay) || !background.overlay.is_finite() {
        return Err("The background strength must be between 0 and 1.".to_string());
    }
    match background.kind.as_str() {
        "color" if background.color.is_none() => {
            return Err("A color background needs a color.".to_string())
        }
        "texture" if background.texture.is_none() => {
            return Err("A texture background needs a texture.".to_string())
        }
        "image" => {
            let image = background
                .image
                .as_deref()
                .ok_or_else(|| "An image background needs an image.".to_string())?;
            if !is_image_data_url(image) {
                return Err(
                    "The background image must be a PNG, JPEG, or WebP data URL.".to_string(),
                );
            }
            if image.len() > MAX_IMAGE_CHARS {
                return Err("The background image is too large.".to_string());
            }
        }
        _ => {}
    }
    Ok(())
}

fn is_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|byte| byte.is_ascii_hexdigit())
}

/// A page paint color: a hex color or a bounded `rgb(r g b / a)` value.
///
/// The page background can sit behind a translucent surface, so the editor also
/// offers `transparent` and `rgb(… / …)` presets. Those are the only two extra
/// forms, and they are checked digit by digit rather than pasted into CSS.
fn is_paint_color(value: &str) -> bool {
    if is_hex_color(value) || value == "transparent" {
        return true;
    }
    let Some(inner) = value
        .strip_prefix("rgb(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    let Some((channels, alpha)) = inner.split_once('/') else {
        return false;
    };
    let mut parts = channels.split_whitespace();
    let channels_ok = (0..3).all(|_| {
        parts
            .next()
            .and_then(|part| part.parse::<u8>().ok())
            .is_some()
    }) && parts.next().is_none();
    let alpha_ok = alpha
        .trim()
        .parse::<f32>()
        .map(|value| value.is_finite() && (0.0..=1.0).contains(&value))
        .unwrap_or(false);
    channels_ok && alpha_ok
}

fn is_image_data_url(value: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "data:image/png;base64,",
        "data:image/jpeg;base64,",
        "data:image/webp;base64,",
    ];
    match PREFIXES.iter().find(|prefix| value.starts_with(**prefix)) {
        Some(prefix) => value[prefix.len()..].bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/' || byte == b'='
        }),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> CustomSkin {
        let mut light = BTreeMap::new();
        light.insert("--ink".to_string(), "#ffffff".to_string());
        CustomSkin {
            id: "custom-8f3a12bc".to_string(),
            name: "Dusk".to_string(),
            base: "mono".to_string(),
            modes: SkinModes {
                light: SkinPalette { tokens: light },
                dark: SkinPalette::default(),
            },
            font: Some("system-sans".to_string()),
            mono: None,
            radius: Some("soft".to_string()),
            background: None,
        }
    }

    #[test]
    fn a_missing_store_is_empty_and_a_round_trip_keeps_the_skin() {
        let root = tempfile::tempdir().unwrap();
        let path = skins_path(root.path());
        assert!(load(&path).is_empty());

        upsert(&path, sample()).unwrap();
        let loaded = load(&path);
        assert_eq!(loaded, vec![sample()]);

        remove(&path, &sample().id).unwrap();
        assert!(load(&path).is_empty());
    }

    #[test]
    fn a_corrupt_store_is_ignored_rather_than_fatal() {
        let root = tempfile::tempdir().unwrap();
        let path = skins_path(root.path());
        fs::write(&path, "{ not json").unwrap();
        assert!(load(&path).is_empty());
    }

    #[test]
    fn unknown_tokens_and_bad_colors_are_rejected() {
        let mut skin = sample();
        skin.modes
            .light
            .tokens
            .insert("--sidebar-width".to_string(), "#ffffff".to_string());
        assert!(validate(&skin).is_err());

        let mut skin = sample();
        skin.modes
            .light
            .tokens
            .insert("--ink".to_string(), "red".to_string());
        assert!(validate(&skin).is_err());
    }

    #[test]
    fn an_unknown_base_or_id_is_rejected() {
        let mut skin = sample();
        skin.base = "nope".to_string();
        assert!(validate(&skin).is_err());

        let mut skin = sample();
        skin.id = "not-custom".to_string();
        assert!(validate(&skin).is_err());
    }

    #[test]
    fn an_image_background_must_be_a_bounded_image_data_url() {
        let mut skin = sample();
        skin.background = Some(SkinBackground {
            kind: "image".to_string(),
            image: Some("data:text/html;base64,AAAA".to_string()),
            ..SkinBackground::default()
        });
        assert!(validate(&skin).is_err());

        skin.background = Some(SkinBackground {
            kind: "image".to_string(),
            image: Some("data:image/png;base64,iVBORw0KGgo=".to_string()),
            ..SkinBackground::default()
        });
        assert!(validate(&skin).is_ok());
    }

    #[test]
    fn a_document_round_trips_and_rejects_a_foreign_file() {
        let document = export_document(&sample()).unwrap();
        assert_eq!(parse_document(&document).unwrap(), sample());
        assert!(parse_document("{\"hello\":1}").is_err());
    }

    #[test]
    fn a_page_paint_accepts_hex_transparent_and_rgb_but_nothing_else() {
        assert!(is_paint_color("#1b1a18"));
        assert!(is_paint_color("transparent"));
        assert!(is_paint_color("rgb(27 26 24 / 0.5)"));
        assert!(!is_paint_color("red"));
        assert!(!is_paint_color("url(https://example.com/x.png)"));
        assert!(!is_paint_color("rgb(300 0 0 / 0.5)"));
        assert!(!is_paint_color("rgb(0 0 0 / 2)"));
        assert!(!is_paint_color("rgb(0 0 0)"));
    }

    #[test]
    fn the_store_caps_the_number_of_skins() {
        let root = tempfile::tempdir().unwrap();
        let path = skins_path(root.path());
        for index in 0..MAX_SKINS {
            let mut skin = sample();
            skin.id = format!("custom-{index:08}");
            upsert(&path, skin).unwrap();
        }
        let mut extra = sample();
        extra.id = "custom-extra1".to_string();
        assert!(upsert(&path, extra).is_err());
    }
}
