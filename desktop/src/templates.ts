import type { TemplateDocument, TemplateKind } from "./types";
import { t, type TranslationKey } from "./i18n/catalog";

/**
 * Presentation copy for templates the desktop did not author.
 *
 * A template is a document: its kind is an enum, its name and description are
 * strings from the `.cowtemplate` file. The backend keeps producing them in
 * English (ADR-0050 §7) and an imported template must show exactly what the
 * file says, so the desktop cannot translate a description it does not own.
 *
 * What it can do is recognise the built-ins it ships and render their known
 * copy in the interface language. Everything else falls back to the document.
 * A built-in's name and description never enter a prompt, so translating them
 * changes nothing the model is told. An agent's `role` and `goal` do enter the
 * prompt (the platform roster and the router read them), so they are not
 * translated: the card and the model must not disagree about who an agent is.
 */

const kindKeys: Record<TemplateKind, TranslationKey> = {
  agent: "settings.team.kind.agent",
  team: "settings.team.kind.team",
};

const builtinIds = [
  "builtin-general-assistant",
  "builtin-research-team",
  "builtin-software-team",
] as const;

type BuiltinId = (typeof builtinIds)[number];

const builtinNameKeys: Record<BuiltinId, TranslationKey> = {
  "builtin-general-assistant": "settings.team.builtin.builtin-general-assistant.name",
  "builtin-research-team": "settings.team.builtin.builtin-research-team.name",
  "builtin-software-team": "settings.team.builtin.builtin-software-team.name",
};

const builtinDescriptionKeys: Record<BuiltinId, TranslationKey> = {
  "builtin-general-assistant":
    "settings.team.builtin.builtin-general-assistant.description",
  "builtin-research-team":
    "settings.team.builtin.builtin-research-team.description",
  "builtin-software-team":
    "settings.team.builtin.builtin-software-team.description",
};

function builtinId(template: TemplateDocument): BuiltinId | null {
  return builtinIds.find((id) => id === template.id) ?? null;
}

/** The template's kind, translated. */
export function templateKindLabel(kind: TemplateKind): string {
  return t(kindKeys[kind]);
}

/** A template's display name: translated for a built-in, verbatim otherwise. */
export function templateName(template: TemplateDocument): string {
  const id = builtinId(template);
  return id ? t(builtinNameKeys[id]) : template.name;
}

/**
 * A template's display description.
 *
 * Returns `null` when the template has none, so the caller can drop the
 * paragraph rather than render an empty one.
 */
export function templateDescription(template: TemplateDocument): string | null {
  const id = builtinId(template);
  if (id) return t(builtinDescriptionKeys[id]);
  return template.description || null;
}
