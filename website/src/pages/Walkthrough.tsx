import { Link } from "react-router-dom";
import { ShowcaseVideo } from "../components/ShowcaseVideo";
import { Meta } from "../components/Meta";
import { RouteVisual } from "../components/RouteVisual";
export default function Walkthrough() {
  return (
    <div className="walkthrough-page">
      <Meta
        title="Recorded walkthrough"
        description="Watch the original ProTube product demonstration. This recording shows an earlier interface."
      />
      <div className="container walkthrough-intro">
        <Link className="text-link" to="/">
          ← Back to ProTube
        </Link>
        <h1 tabIndex={-1}>ProTube, in practice.</h1>
        <p>The original recording, without the homepage preview limit.</p>
      </div>
      <ShowcaseVideo full />
      <div className="container">
        <RouteVisual kind="fate" wide />
      </div>
    </div>
  );
}
