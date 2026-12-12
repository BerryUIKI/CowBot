import darkWordmark from "./assets/cowbot-wordmark-dark.svg";
import lightWordmark from "./assets/cowbot-wordmark-light.svg";
import { useAppearance } from "./appearance";

/**
 * The CowBot wordmark, with the artwork that matches the resolved mode.
 *
 * Two files rather than a CSS filter: the wordmark is drawn with a mask, so a
 * filter would also tint the cow and change its weight. The two SVGs differ
 * only in stroke color, so the box is the same in both modes.
 */
export default function Wordmark({ className = "wordmark" }: { className?: string }) {
  const { resolvedMode } = useAppearance();
  return (
    <img
      className={className}
      src={resolvedMode === "light" ? lightWordmark : darkWordmark}
      alt="CowBot"
    />
  );
}
