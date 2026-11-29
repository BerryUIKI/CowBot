//! Avatars, and the profile fields that travel with one (ADR-0068).
//!
//! An avatar is stored in the row it belongs to as a `data:` URL, so every path
//! that already moves a user or an agent row — the server's JSON, a `.cowpkg`,
//! a local database — carries the picture without a second transport. That
//! choice is only safe with a bound, so this module is the one place that
//! decides what an avatar may be: a caller that skipped it could store a
//! megabyte in a column the API returns on every request.
//!
//! [`normalize_avatar`] is deliberately the only policy: the local client, the
//! server route, and the package importer all call it, so a limit cannot drift
//! between them.

use crate::error::{CowError, CowResult};

/// Longest accepted avatar string, in bytes.
///
/// A 128×128 JPEG at quality 80 is roughly 5–12 KB, which base64 turns into
/// 7–16 KB. The cap is well above that so a slightly busier picture still fits,
/// and well below anything that would make a member list expensive to read.
pub const MAX_AVATAR_BYTES: usize = 64 * 1024;

/// Image types a `data:` avatar may declare.
///
/// The desktop always sends JPEG, because that is what its canvas produces. PNG
/// and WebP are accepted so a different client — or a hand-built request — is
/// not forced to transcode, and so a test can use a tiny fixture of either.
const ALLOWED_TYPES: [&str; 3] = ["image/jpeg", "image/png", "image/webp"];

/// Longest accepted display name, in characters.
pub const MAX_DISPLAY_NAME: usize = 80;

/// Validate an avatar and return the value to store.
///
/// An empty string means "no avatar" and is always accepted — that is how a
/// person removes one. Anything else must be a base64 `data:` URL of an allowed
/// image type within [`MAX_AVATAR_BYTES`].
pub fn normalize_avatar(input: &str) -> CowResult<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.len() > MAX_AVATAR_BYTES {
        return Err(CowError::Config(format!(
            "an avatar must be at most {} KB",
            MAX_AVATAR_BYTES / 1024
        )));
    }
    let Some(rest) = trimmed.strip_prefix("data:") else {
        return Err(CowError::Config(
            "an avatar must be a data: URL".to_string(),
        ));
    };
    let Some((meta, payload)) = rest.split_once(',') else {
        return Err(CowError::Config(
            "an avatar is missing its data: URL payload".to_string(),
        ));
    };
    let Some((mime, encoding)) = meta.split_once(';') else {
        return Err(CowError::Config(
            "an avatar must declare base64 encoding".to_string(),
        ));
    };
    if encoding != "base64" {
        return Err(CowError::Config(
            "an avatar must be base64-encoded".to_string(),
        ));
    }
    if !ALLOWED_TYPES.contains(&mime) {
        return Err(CowError::Config(format!(
            "an avatar must be one of {}",
            ALLOWED_TYPES.join(", ")
        )));
    }
    if payload.is_empty() {
        return Err(CowError::Config("an avatar has no image data".to_string()));
    }
    // The payload is not decoded here: the desktop produced it from a canvas,
    // and a server that decoded every avatar it was handed would spend work on
    // a value it only ever stores and returns. Browsers refuse a broken one, so
    // the failure surfaces where the picture would have appeared.
    Ok(trimmed.to_string())
}

/// Validate a display name and return the value to store.
pub fn normalize_display_name(input: &str) -> CowResult<String> {
    let name = input.trim();
    if name.is_empty() {
        return Err(CowError::Config("a name is required".to_string()));
    }
    if name.chars().count() > MAX_DISPLAY_NAME {
        return Err(CowError::Config(format!(
            "a name must be {MAX_DISPLAY_NAME} characters or fewer"
        )));
    }
    Ok(name.to_string())
}

/// Validate an email address and return the value to store, lowercased.
///
/// The shape check is the same one invitation redemption uses: one `@`, a
/// non-empty local part, and a domain that holds no second `@`. Deliberately
/// not a full RFC parse — the address is a label people type, and a stricter
/// pattern would reject working addresses to catch nothing.
pub fn normalize_email(input: &str) -> CowResult<String> {
    let email = input.trim().to_lowercase();
    let looks_like_email = email
        .split_once('@')
        .map(|(local, domain)| !local.is_empty() && !domain.is_empty() && !domain.contains('@'))
        .unwrap_or(false);
    if !looks_like_email {
        return Err(CowError::Config("enter a valid email address".to_string()));
    }
    Ok(email)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_avatar_clears_it() {
        assert_eq!(normalize_avatar("").unwrap(), "");
        assert_eq!(normalize_avatar("   ").unwrap(), "");
    }

    #[test]
    fn a_jpeg_data_url_is_accepted_verbatim() {
        let avatar = "data:image/jpeg;base64,/9j/4AAQSkZJRg==";
        assert_eq!(normalize_avatar(avatar).unwrap(), avatar);
    }

    #[test]
    fn png_and_webp_are_accepted_too() {
        for avatar in [
            "data:image/png;base64,iVBORw0KGgo=",
            "data:image/webp;base64,UklGRg==",
        ] {
            assert!(normalize_avatar(avatar).is_ok(), "got {avatar}");
        }
    }

    #[test]
    fn a_url_that_is_not_an_image_is_refused() {
        // An SVG is markup, and markup in an avatar is a script surface.
        let error = normalize_avatar("data:image/svg+xml;base64,PHN2Zz4=").unwrap_err();
        assert!(error.to_string().contains("must be one of"), "got {error}");
        let error = normalize_avatar("https://example.com/me.png").unwrap_err();
        assert!(error.to_string().contains("data: URL"), "got {error}");
    }

    #[test]
    fn a_data_url_without_base64_is_refused() {
        let error = normalize_avatar("data:image/png,<svg/>").unwrap_err();
        assert!(
            error.to_string().contains("base64") || error.to_string().contains("encoding"),
            "got {error}"
        );
    }

    #[test]
    fn an_avatar_over_the_cap_is_refused() {
        let oversized = format!("data:image/jpeg;base64,{}", "A".repeat(MAX_AVATAR_BYTES));
        let error = normalize_avatar(&oversized).unwrap_err();
        assert!(error.to_string().contains("KB"), "got {error}");
    }

    #[test]
    fn a_name_must_be_present_and_bounded() {
        assert_eq!(normalize_display_name("  Ada  ").unwrap(), "Ada");
        assert!(normalize_display_name("   ").is_err());
        assert!(normalize_display_name(&"a".repeat(MAX_DISPLAY_NAME)).is_ok());
        assert!(normalize_display_name(&"a".repeat(MAX_DISPLAY_NAME + 1)).is_err());
    }

    #[test]
    fn an_email_is_lowercased_and_shape_checked() {
        assert_eq!(
            normalize_email("  Ada@Example.COM ").unwrap(),
            "ada@example.com"
        );
        for bad in ["ada", "@example.com", "ada@", "a@b@c"] {
            assert!(normalize_email(bad).is_err(), "accepted {bad}");
        }
    }
}
