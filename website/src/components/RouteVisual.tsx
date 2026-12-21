const media = {
  bocchi: {
    src: "/media/hero-bocchi-dance.webm",
    poster: "/media/hero-bocchi-poster.jpg",
    label: "Bocchi dancing",
    width: 480,
    height: 476,
  },
  chika: {
    src: "/media/home-chika-dance.webm",
    poster: "/media/home-chika-poster.jpg",
    label: "Chika dancing with joy",
    width: 384,
    height: 377,
  },
  ascii: {
    src: "/media/home-ascii-dance.webm",
    poster: "/media/home-ascii-poster.jpg",
    label: "ASCII-art girl dancing in a terminal window",
    width: 480,
    height: 480,
  },
  gengar: {
    src: "/media/home-gengar-grin.webm",
    poster: "/media/home-gengar-poster.jpg",
    label: "Gengar grinning",
    width: 480,
    height: 480,
  },
  chuunibyou: {
    src: "/media/route-chuunibyou.webm",
    poster: "/media/route-chuunibyou-poster.jpg",
    label: "An anime girl pointing at you",
    width: 480,
    height: 480,
  },
  lonely: {
    src: "/media/route-lonely.webm",
    poster: "/media/route-lonely-poster.jpg",
    label: "Bocchi dancing at sunset",
    width: 420,
    height: 560,
  },
  fate: {
    src: "/media/route-fate.webm",
    poster: "/media/route-fate-poster.jpg",
    label: "A glowing red sword flying forward",
    width: 640,
    height: 360,
  },
  spoiler: {
    src: "/media/route-spoiler.webm",
    poster: "/media/route-spoiler-poster.jpg",
    label: "A purple character looking over suspiciously",
    width: 560,
    height: 315,
  },
  cid: {
    src: "/media/route-cid.webm",
    poster: "/media/route-cid-poster.jpg",
    label: "A figure surrounded by purple energy",
    width: 560,
    height: 266,
  },
  nino: {
    src: "/media/route-nino.webm",
    poster: "/media/route-nino-poster.jpg",
    label: "Nino standing at a station map",
    width: 560,
    height: 315,
  },
} as const;

export type RouteVisualKind = keyof typeof media;

export function RouteVisual({
  kind,
  wide = false,
}: {
  kind: RouteVisualKind;
  wide?: boolean;
}) {
  const item = media[kind];
  return (
    <figure className={"route-visual" + (wide ? " route-visual--wide" : "")}>
      <video
        src={item.src}
        poster={item.poster}
        width={item.width}
        height={item.height}
        autoPlay
        muted
        loop
        playsInline
        preload="metadata"
        role="img"
        aria-label={item.label}
      />
    </figure>
  );
}
