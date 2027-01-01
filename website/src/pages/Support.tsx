import { ArrowRight, Github, HeartHandshake, ShieldCheck } from "lucide-react";
import { Link } from "react-router-dom";
import { Meta } from "../components/Meta";
import { SupportProject } from "../components/SupportProject";
import { External } from "../App";
import { REPO, TELEGRAM } from "../config";

export default function Support() {
  return (
    <div className="container support-page">
      <Meta
        title="Support ProTube"
        description="Support open-source ProTube development via UPI or Solana, or reach out to the maintainer."
      />
      <section className="page-hero support-hero">
        <span className="eyebrow">Support open development</span>
        <h1>Keep ProTube fast, private, and free.</h1>
        <p className="lead">
          ProTube runs locally on your machine with no ads, telemetry, or
          paywalls. Optional contributions go directly to the developer and help
          fund cross-platform builds and ongoing extractor maintenance.
        </p>
      </section>

      <SupportProject />

      <section className="support-pillars" aria-label="How support helps">
        <div className="support-pillar">
          <HeartHandshake size={20} aria-hidden="true" />
          <h2>Direct to the developer</h2>
          <p>
            No middlemen or subscriptions. Every contribution goes directly to
            maintaining ProTube and shipping new platform fixes.
          </p>
        </div>
        <div className="support-pillar">
          <ShieldCheck size={20} aria-hidden="true" />
          <h2>Always optional</h2>
          <p>
            Every feature — 1080p/4K video, MP3 audio, carousels, LAN mode, and
            auto-updates — stays 100% open under the MIT License.
          </p>
        </div>
      </section>

      <section className="support-links">
        <Link className="button primary" to="/download">
          Download ProTube <ArrowRight size={16} />
        </Link>
        <Link className="button" to="/contact">
          Contact & bug reports
        </Link>
        <External className="button" href={TELEGRAM}>
          Telegram (@coder_chandan)
        </External>
        <External className="button" href={REPO}>
          <Github size={16} aria-hidden="true" /> GitHub repository
        </External>
      </section>
    </div>
  );
}
