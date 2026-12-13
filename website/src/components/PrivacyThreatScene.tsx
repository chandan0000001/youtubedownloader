import { FileWarning, Globe, Server, ShieldAlert } from "lucide-react";

export function PrivacyThreatScene({ active }: { active: boolean }) {
  return (
    <div
      className="privacy-threat-scene"
      data-active={active}
      role="img"
      aria-label="Illustrative third-party download path: a link goes to a remote service and a returned file reaches your device. The service and file require your trust."
    >
      <div className="threat-scene-label">
        <span>REMOTE DOWNLOAD PATH</span>
        <span>Illustrative risk</span>
      </div>
      <div className="threat-scene-route" aria-hidden="true">
        <span className="threat-scene-node">
          <Globe size={18} />
          <small>Browser</small>
        </span>
        <span className="threat-scene-link">
          <i />
        </span>
        <span className="threat-scene-node remote">
          <Server size={18} />
          <small>Remote host</small>
        </span>
        <span className="threat-scene-link return">
          <i />
        </span>
        <span className="threat-scene-file">
          <FileWarning size={21} />
        </span>
      </div>
      <strong>
        <ShieldAlert size={15} /> A file comes back through a service you must
        trust.
      </strong>
      <p>Redirects and returned files vary by provider.</p>
    </div>
  );
}
