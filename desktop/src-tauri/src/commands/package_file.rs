//! Recoverable package-file replacement for workspace export (issue #378),
//! split from `commands/workspace.rs` for the source ratchet (ADR-0095).

use super::*;

/// Move `bytes` into `path` without ever losing a previous file.
///
/// Writes a temporary sibling, then renames it over the destination. When the
/// platform refuses an over-existing rename (Windows), the destination is
/// moved to a backup name first; a failed final rename restores that backup
/// byte for byte before the temporary file is cleaned up. `rename` is
/// injectable so tests can force the final rename to fail.
pub(crate) fn replace_package_file(
    path: &Path,
    bytes: &[u8],
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    let temporary = path.with_extension("cowpkg.tmp");
    std::fs::write(&temporary, bytes)
        .map_err(|error| format!("failed to write {}: {error}", temporary.display()))?;

    if !path.exists() {
        if let Err(error) = rename(&temporary, path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(format!("failed to write {}: {error}", path.display()));
        }
        return Ok(());
    }

    // Keep the previous package under a sibling backup name until the new one
    // is in place. The backup lives beside the destination so the final rename
    // stays on one filesystem.
    let backup = path.with_extension(format!("cowpkg.bak-{}", std::process::id()));
    let _ = std::fs::remove_file(&backup);
    if let Err(error) = std::fs::rename(path, &backup) {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("failed to replace {}: {error}", path.display()));
    }
    match rename(&temporary, path) {
        Ok(()) => {
            let _ = std::fs::remove_file(&backup);
            Ok(())
        }
        Err(error) => {
            // Restore the previous package; if restoring also fails, keep the
            // backup rather than deleting it so the bytes stay recoverable.
            if std::fs::rename(&backup, path).is_err() {
                return Err(format!(
                    "failed to write {}: {error}; the previous package is preserved at {}",
                    path.display(),
                    backup.display()
                ));
            }
            let _ = std::fs::remove_file(&temporary);
            let _ = parent;
            Err(format!("failed to write {}: {error}", path.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_export_replacement_keeps_the_previous_package() {
        let dir = std::env::temp_dir().join(format!(
            "cowbot-export-replace-{}",
            cowbot_core::identity::WorkspaceId::random().0
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("workspace.cowpkg");
        let original = b"previous backup bytes";
        std::fs::write(&target, original).unwrap();

        let result = replace_package_file(&target, b"new bytes", |_from, _to| {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "forced rename failure",
            ))
        });

        assert!(result.is_err());
        assert_eq!(std::fs::read(&target).unwrap(), original);
        assert!(!target.with_extension("cowpkg.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn successful_export_replacement_writes_the_new_package() {
        let dir = std::env::temp_dir().join(format!(
            "cowbot-export-replace-{}",
            cowbot_core::identity::WorkspaceId::random().0
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("workspace.cowpkg");
        std::fs::write(&target, b"old").unwrap();

        replace_package_file(&target, b"new", |from, to| std::fs::rename(from, to)).unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
