import { useEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, Pause, Play } from "lucide-react";

const scenes = [
  { title: "Night shift", sheet: "/scenes/night-shift.webp" },
  { title: "Buffer buddy", sheet: "/scenes/standby.webp" },
  {
    title: "Console cat",
    eyes: "◕        ◕",
    blink: "―        ―",
    drawing: String.raw`      /\          /\
     /  '-.____.-'  \
    |   ◕        ◕   |
  --+--     __     --+--
     '.   \____/   .'
   .---'----------'---.
   |  .------------.  |
   |  |   > play_  |  |
   |  '------------'  |
   '-----[ •  • ]-----'`,
  },
  {
    title: "Lunar radio",
    eyes: "•   •",
    blink: "-   -",
    drawing: String.raw`       __     __       +
      / /    / /
     / /____/ /       .
    (    •   • )     ))
     \    ᴥ   /    .'
    / '------' \  /
  .---------------.
  |  ((( ◉ )))  ▤ |
  |  FM · · ┃ · · |
  '---------------'`,
  },
  {
    title: "Pocket drive",
    eyes: ".  .",
    blink: "^  ^",
    drawing: String.raw`      ______________
     /              \
    |   __________   |
    |  |   .  .   |  |
    |  |   \__/   |  |
    |  |__________|  |
    |    +     o o   |
    |        ___     |
     \______________/
          |   |`,
  },
];

export function StudioScreen({ status }: { status: string }) {
  const [index, setIndex] = useState(0);
  const [paused, setPaused] = useState(false);
  const [inView, setInView] = useState(false);
  const [visible, setVisible] = useState(!document.hidden);
  const ref = useRef<HTMLElement>(null);
  useEffect(() => {
    const observer = new IntersectionObserver(([entry]) =>
      setInView(entry.isIntersecting),
    );
    if (ref.current) observer.observe(ref.current);
    const sync = () => setVisible(!document.hidden);
    document.addEventListener("visibilitychange", sync);
    return () => {
      observer.disconnect();
      document.removeEventListener("visibilitychange", sync);
    };
  }, []);
  const scene = scenes[index];
  const step = (delta: number) =>
    setIndex((i) => (i + delta + scenes.length) % scenes.length);
  const [beforeEyes, afterEyes] = scene.drawing
    ? scene.drawing.split(scene.eyes)
    : [];
  return (
    <section
      ref={ref}
      className="studio-screen"
      aria-labelledby="studio-heading"
      data-playing={inView && visible && !paused}
    >
      <div className="poster">
        <div className="poster-heading">
          <h1 id="studio-heading">
            Download
            <br />
            studio<span>.</span>
          </h1>
          <p>
            YouTube &amp; Music <i>/</i> Instagram <i>/</i> X
          </p>
        </div>
        <div className="art-stage" aria-hidden="true">
          <span className="registration reg-top">+</span>
          {scene.sheet ? (
            <div
              key={index}
              className="art-cels"
              style={{ backgroundImage: `url("${scene.sheet}")` }}
            />
          ) : (
            <pre key={index} className="art-text">
              {beforeEyes}
              <span className="art-eyes" data-blink={scene.blink}>
                <span>{scene.eyes}</span>
              </span>
              {afterEyes}
            </pre>
          )}
          <span className="registration reg-bottom">+</span>
        </div>
      </div>
      <div className="screen-rail">
        <span className="deck-status">
          <i />
          {status}
        </span>
        <div
          className="scene-controls"
          role="group"
          aria-label="Artwork controls"
        >
          <button
            title="Previous artwork"
            aria-label="Previous artwork"
            onClick={() => step(-1)}
          >
            <ChevronLeft size={16} />
          </button>
          <span aria-live="polite">{scene.title}</span>
          <button
            title="Next artwork"
            aria-label="Next artwork"
            onClick={() => step(1)}
          >
            <ChevronRight size={16} />
          </button>
          <button
            className="motion-toggle"
            aria-label={paused ? "Play animation" : "Pause animation"}
            title={paused ? "Play animation" : "Pause animation"}
            onClick={() => setPaused(!paused)}
          >
            {paused ? <Play size={13} /> : <Pause size={13} />}
          </button>
        </div>
      </div>
    </section>
  );
}
