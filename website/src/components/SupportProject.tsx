import { useEffect, useRef, useState } from "react";
import { Check, Copy, Heart, QrCode, Wallet } from "lucide-react";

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
      setStatus("Select address");
    }
    timer.current = setTimeout(() => setStatus(""), 2400);
  };
  return (
    <div className="support-address">
      <code tabIndex={0}>{value}</code>
      <button type="button" onClick={copy} aria-label={`Copy ${label}`}>
        {status === "Copied" ? <Check size={15} /> : <Copy size={15} />}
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
        <Heart size={20} aria-hidden="true" />
        <h2 id="support-heading">Ways to contribute</h2>
      </div>
      <div className="support-cards">
        <article className="support-card">
          <div className="support-card-head">
            <QrCode size={18} aria-hidden="true" />
            <div>
              <h3>UPI (India)</h3>
              <p>Scan with any UPI app or copy the UPI ID.</p>
            </div>
          </div>
          <figure className="support-qr">
            <img
              src={supportDetails.qr}
              width="220"
              height="220"
              alt="UPI donation QR code"
              loading="lazy"
              decoding="async"
            />
          </figure>
          <PaymentAddress label="UPI ID" value={supportDetails.upi} />
        </article>

        <article className="support-card">
          <div className="support-card-head">
            <Wallet size={18} aria-hidden="true" />
            <div>
              <h3>Solana · SOL</h3>
              <p>Send SOL directly on the Solana mainnet.</p>
            </div>
          </div>
          <div className="support-network-note">
            <span>Network</span>
            <strong>Solana Mainnet</strong>
          </div>
          <PaymentAddress
            label="Solana address"
            value={supportDetails.solana}
          />
        </article>
      </div>
    </section>
  );
}
