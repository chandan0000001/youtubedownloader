import { useEffect, useRef, useState } from "react";
import { Check, Copy, Heart } from "lucide-react";

import { supportDetails } from "../support";

function PaymentAddress({ label, value }: { label: string; value: string }) {
  const [status, setStatus] = useState("");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const copy = async () => {
    clearTimeout(timer.current);
    try {
      await navigator.clipboard.writeText(value);
      setStatus("Copied");
    } catch {
      setStatus("Select the address to copy");
    }
    timer.current = setTimeout(() => setStatus(""), 2400);
  };
  return (
    <div className="support-address">
      <code tabIndex={0}>{value}</code>
      <button type="button" onClick={copy} aria-label={`Copy ${label}`}>
        {status === "Copied" ? <Check size={16} /> : <Copy size={16} />}
        <span aria-live="polite">{status || "Copy"}</span>
      </button>
    </div>
  );
}

export function SupportProject() {
  return (
    <section
      className="support-section"
      id="support"
      aria-labelledby="support-heading"
    >
      <div className="support-heading">
        <Heart size={23} aria-hidden="true" />
        <h2 id="support-heading">Support ProTube.</h2>
      </div>
      <p className="support-intro">
        Your support helps us keep building ProTube in the open, maintaining it
        and improving it for everyone. Contributions are optional and go
        directly to the developer.
      </p>
      <div className="support-layout">
        <figure className="support-qr">
          <img
            src={supportDetails.qr}
            width="362"
            height="362"
            alt="UPI donation QR code"
            loading="lazy"
            decoding="async"
          />
          <figcaption>Scan with your UPI app.</figcaption>
        </figure>
        <div className="support-methods">
          <div>
            <h3>UPI</h3>
            <p>Scan the QR code or copy the UPI ID.</p>
            <PaymentAddress label="UPI ID" value={supportDetails.upi} />
          </div>
          <div>
            <h3>Solana · SOL</h3>
            <p>Send SOL using the Solana network.</p>
            <PaymentAddress
              label="Solana address"
              value={supportDetails.solana}
            />
          </div>
        </div>
      </div>
    </section>
  );
}
