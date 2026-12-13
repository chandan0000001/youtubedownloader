import { useEffect, useRef, useState } from "react";
import { Check, Copy, TerminalSquare } from "lucide-react";
export function Command({
  code,
  shell = "bash",
  explanation,
  expected,
}: {
  code: string;
  shell?: string;
  explanation?: string;
  expected?: string;
}) {
  const [status, setStatus] = useState("");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  async function copy() {
    clearTimeout(timer.current);
    try {
      await navigator.clipboard.writeText(code);
      setStatus("Copied");
    } catch {
      setStatus("Select the command to copy");
    }
    timer.current = setTimeout(() => setStatus(""), 2400);
  }
  return (
    <div className="command">
      <div className="command-bar">
        <span className="command-shell">
          <TerminalSquare size={15} />
          {shell}
        </span>
        <button
          type="button"
          onClick={copy}
          aria-label={"Copy " + shell + " command"}
        >
          {status === "Copied" ? <Check size={15} /> : <Copy size={15} />}
          <span aria-live="polite">{status || "Copy"}</span>
        </button>
      </div>
      <pre tabIndex={0}>
        <code>{code}</code>
      </pre>
      {explanation && (
        <details>
          <summary>What this does</summary>
          <p>{explanation}</p>
        </details>
      )}
      {expected && <p className="expected">Expected result · {expected}</p>}
    </div>
  );
}
