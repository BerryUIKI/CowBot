import { t } from "./i18n/catalog";

export function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return t("errors.unexpected");
}

/** The kinds of failure the official API reports, as the backend names them. */
export type OfficialFailureKind =
  | "unauthorized"
  | "disabled"
  | "throttled"
  | "conflict"
  | "gone"
  | "unavailable"
  | "malformed";

export interface OfficialFailure {
  kind: OfficialFailureKind;
  /** The gateway's own message, in English. */
  message: string;
}

const officialKinds: OfficialFailureKind[] = [
  "unauthorized",
  "disabled",
  "throttled",
  "conflict",
  "gone",
  "unavailable",
  "malformed",
];

/**
 * Split an official-API failure into the part the interface can translate and
 * the gateway's own words.
 *
 * `official_error` in the backend writes `official:<kind>:<message>`; anything
 * that does not start that way is a different error and is left to
 * {@link errorMessage}. Splitting on the first two colons keeps a message that
 * contains colons intact.
 */
export function officialFailure(error: unknown): OfficialFailure | null {
  if (typeof error !== "string") return null;
  const parts = error.split(":");
  if (parts.length < 3 || parts[0] !== "official") return null;
  const kind = parts[1] as OfficialFailureKind;
  if (!officialKinds.includes(kind)) return null;
  return { kind, message: parts.slice(2).join(":") };
}
