import {
  ArrowRight,
  FileCode2,
  FileVideo2,
  Globe,
  Monitor,
  Server,
  ShieldAlert,
} from "lucide-react";

export function PrivacyThreatScene({ stage }: { stage: number }) {
  return (
    <div
      className="privacy-threat-scene"
      data-stage={stage}
      role="img"
      aria-label="Illustrative risk: a media link is sent to a third-party server. The server could return an altered or bundled executable. Running untrusted code can compromise a device."
    >
      <div className="threat-scene-label">
        <span>THIRD-PARTY DOWNLOAD PATH</span>
        <span>Illustrative risk · not a detected attack</span>
      </div>
      <div className="threat-flow">
        <div
          className="privacy-route-node threat-flow-node"
          data-privacy-step="0"
          data-active={stage >= 0}
        >
          <span className="privacy-node-icon threat-flow-icon">
            <Globe size={23} />
          </span>
          <strong>Your browser</strong>
          <small>Send a media link</small>
        </div>
        <span className="threat-flow-connector" aria-hidden="true">
          <i data-packet="outbound" />
          <ArrowRight size={18} />
        </span>
        <div
          className="privacy-route-node threat-server-card"
          data-privacy-step="1"
          data-active={stage >= 1}
        >
          <div className="threat-server-heading">
            <span className="privacy-node-icon threat-flow-icon">
              <Server size={21} />
            </span>
            <span>
              <strong>Third-party server</strong>
              <small>It controls the returned file</small>
            </span>
          </div>
          <div className="threat-server-file">
            <FileVideo2 size={18} />
            <span>requested_video.mp4</span>
            <small>Requested</small>
          </div>
          <div className="threat-server-file threat-scene-payload">
            <FileCode2 size={18} />
            <span>unexpected_payload.exe</span>
            <small>Possible addition</small>
          </div>
        </div>
        <span className="threat-flow-connector return" aria-hidden="true">
          <i data-packet="return" />
          <ArrowRight size={18} />
        </span>
        <div
          className="privacy-route-node threat-flow-node device"
          data-privacy-step="2"
          data-active={stage >= 2}
        >
          <span className="privacy-node-icon threat-flow-icon">
            <Monitor size={23} />
          </span>
          <strong>Your device</strong>
          <small>Inspect before opening</small>
          <span className="threat-device-alert">
            <ShieldAlert size={15} /> Running untrusted code can compromise it
          </span>
        </div>
      </div>
      <p>
        A service may alter or bundle files. Running untrusted code can put your
        device at risk; this is not how every site behaves.
      </p>
    </div>
  );
}
