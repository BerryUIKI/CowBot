import { useEffect, useRef } from "react";
import type { ReactNode } from "react";

import { useT } from "./i18n";

interface ModalProps {
  title: string;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  className?: string;
}

const FOCUSABLE =
  'a[href], button:not([disabled]), textarea:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

function focusableWithin(panel: HTMLElement): HTMLElement[] {
  return Array.from(panel.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    (element) => element.getAttribute("aria-hidden") !== "true",
  );
}

/**
 * Mark everything outside the dialog's ancestor chain as inert so Tab and
 * assistive technology stay inside the open dialog (issue #377).
 *
 * Returns a cleanup that restores exactly the attributes this call changed.
 */
function inertBackground(panel: HTMLElement): () => void {
  const changed: { element: HTMLElement; hadInert: boolean }[] = [];
  const mark = (element: HTMLElement) => {
    if (element === panel || element.hasAttribute("inert")) return;
    changed.push({
      element,
      hadInert: element.hasAttribute("inert"),
    });
    element.setAttribute("inert", "");
  };
  let node: HTMLElement | null = panel;
  while (node && node !== document.body) {
    const parent: HTMLElement | null = node.parentElement;
    if (!parent) break;
    for (const sibling of Array.from(parent.children)) {
      if (sibling !== node && sibling instanceof HTMLElement) mark(sibling);
    }
    node = parent;
  }
  return () => {
    for (const { element, hadInert } of changed) {
      if (!hadInert) element.removeAttribute("inert");
    }
  };
}

export default function Modal({
  title,
  onClose,
  children,
  footer,
  className,
}: ModalProps) {
  const t = useT();
  const panelRef = useRef<HTMLDivElement | null>(null);

  // Restore focus to the opener when the dialog closes (issue #377).
  useEffect(() => {
    const opener =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    return () => {
      if (opener && opener.isConnected) opener.focus();
    };
  }, []);

  useEffect(() => {
    const panel = panelRef.current;
    if (!panel) return;
    const restoreInert = inertBackground(panel);

    const handleKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        onClose();
        return;
      }
      if (event.key !== "Tab") return;
      const items = focusableWithin(panel);
      if (items.length === 0) {
        event.preventDefault();
        panel.focus();
        return;
      }
      const first = items[0];
      const last = items[items.length - 1];
      const active = document.activeElement;
      const inside = active instanceof Node && panel.contains(active);
      if (event.shiftKey) {
        if (!inside || active === first || active === panel) {
          event.preventDefault();
          last.focus();
        }
      } else if (!inside || active === last) {
        event.preventDefault();
        first.focus();
      }
    };

    const handleFocus = (event: FocusEvent) => {
      const target = event.target;
      if (target instanceof Node && !panel.contains(target)) {
        const items = focusableWithin(panel);
        (items[0] ?? panel).focus();
      }
    };

    document.addEventListener("keydown", handleKey);
    document.addEventListener("focusin", handleFocus);
    return () => {
      restoreInert();
      document.removeEventListener("keydown", handleKey);
      document.removeEventListener("focusin", handleFocus);
    };
  }, [onClose]);

  useEffect(() => {
    const panel = panelRef.current;
    if (!panel) return;
    const field = panel.querySelector<HTMLElement>("input, textarea, select");
    (field ?? focusableWithin(panel)[0] ?? panel).focus();
  }, []);

  return (
    <div
      className="modal-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        className={`modal${className ? ` ${className}` : ""}`}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        tabIndex={-1}
        ref={panelRef}
      >
        <header className="modal-head">
          <h2 className="modal-title">{title}</h2>
          <button
            type="button"
            className="icon-button modal-close"
            aria-label={t("modal.close")}
            onClick={onClose}
          >
            ×
          </button>
        </header>
        <div className="modal-body">{children}</div>
        {footer ? <footer className="modal-foot">{footer}</footer> : null}
      </div>
    </div>
  );
}
