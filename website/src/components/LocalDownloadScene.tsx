import {
  Check,
  FileVideo2,
  Folder,
  HardDrive,
  TerminalSquare,
} from "lucide-react";

export function LocalDownloadScene() {
  return (
    <div
      className="local-download-scene"
      role="img"
      aria-label="Illustrative ProTube terminal workflow: storage preflight, local download and processing, then save the media to a chosen folder."
    >
      <div className="local-terminal-bar">
        <span className="terminal-lights" aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
        <span>
          <TerminalSquare size={14} /> protube — local terminal
        </span>
        <small>WORKFLOW EXAMPLE</small>
      </div>
      <div className="local-terminal-body">
        <p className="local-terminal-command">$ protube</p>
        <p>
          <Check size={14} /> Storage preflight complete
        </p>
        <p>
          <Check size={14} /> Download and processing on this host
        </p>
        <div className="local-terminal-progress" aria-hidden="true">
          <span />
        </div>
        <div className="local-terminal-file">
          <FileVideo2 size={17} />
          <strong>media-file.mp4</strong>
          <span>Saved</span>
        </div>
        <div className="local-terminal-path">
          <Folder size={14} />
          <code>~/Downloads/ProDownloader/</code>
          <HardDrive size={14} />
        </div>
      </div>
      <p className="local-terminal-caption">
        No hosted ProTube downloader in between. Platform requests and external
        tools remain separate trust boundaries.
      </p>
    </div>
  );
}
