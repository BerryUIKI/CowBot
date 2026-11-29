import { useCallback, useState } from "react";

/**
 * Read a picture a person picked and hand back a square `data:` URL.
 *
 * The browser does the work — decode, centre-crop, scale, re-encode — so the
 * Rust side never needs an image decoder and the server never accepts an
 * arbitrary file. Everything that is stored goes through here, which is why the
 * size the server enforces can be far larger than anything this produces.
 *
 * A square crop from the centre rather than a stretch: portraits and logos both
 * look wrong when squeezed, and a crop is what every other product does.
 */

/** The largest square an avatar is stored at, in pixels. */
const AVATAR_SIZE = 128;

/** JPEG quality. Below ~0.75 a face starts to show blocking at this size. */
const AVATAR_QUALITY = 0.82;

/** What the user is told when a file is not a picture this can read. */
export const AVATAR_ERROR = "That file could not be read as an image.";

export async function fileToAvatar(file: File): Promise<string> {
  const bitmap = await createImageBitmap(file);
  try {
    const side = Math.min(bitmap.width, bitmap.height);
    const left = Math.floor((bitmap.width - side) / 2);
    const top = Math.floor((bitmap.height - side) / 2);

    const canvas = document.createElement("canvas");
    canvas.width = AVATAR_SIZE;
    canvas.height = AVATAR_SIZE;
    const context = canvas.getContext("2d");
    if (!context) throw new Error(AVATAR_ERROR);
    // A JPEG has no alpha, so a transparent PNG would otherwise composite onto
    // black. White matches what every avatar circle sits on in this UI.
    context.fillStyle = "#ffffff";
    context.fillRect(0, 0, AVATAR_SIZE, AVATAR_SIZE);
    context.drawImage(bitmap, left, top, side, side, 0, 0, AVATAR_SIZE, AVATAR_SIZE);
    return canvas.toDataURL("image/jpeg", AVATAR_QUALITY);
  } finally {
    bitmap.close();
  }
}

interface AvatarPickerProps {
  /** The picture currently set, or empty. */
  value: string;
  /** Called with a new `data:` URL, or `""` when the picture is removed. */
  onChange: (avatar: string) => void;
  /** Shown above the preview. */
  label: string;
  /** The name the initials fall back to when there is no picture. */
  name: string;
  /** Whether the surrounding form is busy. */
  disabled?: boolean;
  uploadLabel: string;
  removeLabel: string;
  errorLabel: string;
}

/**
 * A preview, a file button, and a remove button.
 *
 * The file input is hidden and opened by the button so the control can look
 * like the rest of the form; it is a plain `<input type="file">` rather than the
 * Tauri dialog plugin because the browser can read a `File` directly and the
 * shell would then have to ship the bytes back over IPC.
 */
export default function AvatarPicker({
  value,
  onChange,
  label,
  name,
  disabled = false,
  uploadLabel,
  removeLabel,
  errorLabel,
}: AvatarPickerProps) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const handleFile = useCallback(
    async (file: File | undefined) => {
      if (!file) return;
      setBusy(true);
      setError(null);
      try {
        onChange(await fileToAvatar(file));
      } catch {
        setError(errorLabel);
      } finally {
        setBusy(false);
      }
    },
    [errorLabel, onChange],
  );

  const initials = name.trim().slice(0, 1).toUpperCase() || "?";

  return (
    <div className="avatar-picker">
      <span className="field-label">{label}</span>
      <div className="avatar-picker-row">
        {value ? (
          <img className="avatar avatar-medium avatar-image" src={value} alt="" />
        ) : (
          <span className="avatar avatar-medium avatar-user">{initials}</span>
        )}
        <label className={`ghost-button${disabled || busy ? " is-disabled" : ""}`}>
          {uploadLabel}
          <input
            type="file"
            accept="image/jpeg,image/png,image/webp"
            hidden
            disabled={disabled || busy}
            onChange={(event) => {
              void handleFile(event.target.files?.[0]);
              // Reset so picking the same file twice still fires a change.
              event.target.value = "";
            }}
          />
        </label>
        {value ? (
          <button
            type="button"
            className="ghost-button danger-text"
            onClick={() => {
              setError(null);
              onChange("");
            }}
            disabled={disabled || busy}
          >
            {removeLabel}
          </button>
        ) : null}
      </div>
      {error ? (
        <p className="dialog-error" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}
