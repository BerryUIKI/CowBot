import { useState } from "react";

import { errorMessage } from "./errors";
import { t } from "./i18n/catalog";
import type { Assignment, AssignmentEvent } from "./types";

interface QuestionFormProps {
  assignment: Assignment;
  events: AssignmentEvent[];
  busy: boolean;
  onAnswer: (assignmentId: string, answer: string) => Promise<void>;
}

/**
 * The answer box for an assignment parked on `needs_input` (ADR-0086).
 *
 * The question is the detail of the assignment's last `needs_input` event,
 * which is where `ask_requester` wrote it. Answering resumes the assignment;
 * the answer is appended to the resumed prompt, so the agent continues the same
 * work rather than starting over.
 */
export default function QuestionForm({
  assignment,
  events,
  busy,
  onAnswer,
}: QuestionFormProps) {
  const [answer, setAnswer] = useState("");
  const [error, setError] = useState<string | null>(null);

  const question = events
    .filter((event) => event.kind === "needs_input")
    .map((event) => event.detail)
    .filter((detail): detail is string => Boolean(detail))
    .at(-1);

  async function submit() {
    const trimmed = answer.trim();
    if (!trimmed || busy) return;
    setError(null);
    try {
      await onAnswer(assignment.id, trimmed);
      setAnswer("");
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  return (
    <div className="assignment-question" role="group" aria-label={t("tasks.detail.answerAria")}>
      <p className="assignment-question-text">
        {question ?? t("tasks.detail.questionMissing")}
      </p>
      <label className="field">
        <span>{t("tasks.detail.answerLabel")}</span>
        <textarea
          value={answer}
          rows={3}
          disabled={busy}
          placeholder={t("tasks.detail.answerPlaceholder")}
          onChange={(event) => setAnswer(event.target.value)}
          onKeyDown={(event) => {
            // Enter sends, Shift+Enter adds a line: the answer is usually one
            // line, and a parked task is waiting on it.
            if (event.key === "Enter" && !event.shiftKey) {
              event.preventDefault();
              void submit();
            }
          }}
        />
      </label>
      {error ? (
        <p className="dialog-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="form-actions">
        <button
          type="button"
          className="primary-button"
          disabled={busy || !answer.trim()}
          onClick={() => void submit()}
        >
          {busy ? t("tasks.detail.answering") : t("tasks.detail.answerSend")}
        </button>
      </div>
    </div>
  );
}
